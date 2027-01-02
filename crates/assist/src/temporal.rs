use jiff::civil::{Date, DateTime, Time, Weekday};
use jiff::{ToSpan, Zoned};
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemporalSpec {
    Now,
    Today,
    Yesterday,
    Tomorrow,
    DayBeforeYesterday,
    DayAfterTomorrow,
    Tonight,
    LastNight,
    Overdue,
    Focus,
    Period {
        shift: RelShift,
        unit: PeriodUnit,
    },
    Rolling {
        dir: RollingDir,
        amount: u32,
        unit: RollingUnit,
    },
    Weekday {
        shift: Option<RelShift>,
        day: Weekday,
        part: Option<DaySuffix>,
    },
    DayNamedWithSuffix {
        base: DayBase,
        suffix: DaySuffix,
    },
    ExactDate(Date),
    ExactDateWithTime(Date, Time),
    ExactMonth(i16, i8),
    MonthOnly {
        month: i8,
        year: Option<i16>,
    },
    ExactYear(i16),
    MonthDay {
        month: i8,
        day: i8,
        year: Option<i16>,
        suffix: Option<DaySuffix>,
    },
    DayOfMonth {
        day: i8,
        suffix: Option<DaySuffix>,
    },
    Holiday {
        kind: HolidayKind,
        year: Option<i16>,
        suffix: Option<DaySuffix>,
    },
    TimeOnly(Time),
    PartOfDayOnly(PartOfDay),
    Since(Box<Self>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelShift {
    This,
    Last,
    Next,
    AfterNext,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeriodUnit {
    Week,
    Weekend,
    Month,
    Year,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RollingDir {
    Past,
    Next,
    In,
    Ago,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RollingUnit {
    Minute,
    Hour,
    Day,
    Week,
    Month,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DayBase {
    Today,
    Yesterday,
    Tomorrow,
    DayBeforeYesterday,
    DayAfterTomorrow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartOfDay {
    Morning,
    Afternoon,
    Evening,
    Night,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DaySuffix {
    Part(PartOfDay),
    Time(Time),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HolidayKind {
    Christmas,
    ChristmasEve,
    NewYear,
    NewYearsEve,
    ValentinesDay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IntervalSpec {
    pub signed_amount: i64,
    pub unit: IntervalUnit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntervalUnit {
    Minute,
    Hour,
    Day,
    Week,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EvaluatedTemporal {
    Instant(String),
    Date(String),
    DateRange { start: String, end: String },
    DateTimeRange { start: String, end: String },
    BeforeDate(String),
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum TemporalError {
    #[error("unrecognized temporal expression `{0}`")]
    InvalidTemporal(String),
    #[error("unrecognized interval expression `{0}`")]
    InvalidInterval(String),
    #[error("missing focused date in session state")]
    MissingFocus,
    #[error("date arithmetic overflow for `{0}`")]
    Overflow(String),
}

impl TemporalSpec {
    pub fn parse(raw: &str) -> Result<Self, TemporalError> {
        let s = raw.trim().to_ascii_lowercase();
        let tokens: Vec<&str> = s.split_whitespace().collect();
        if tokens.is_empty() {
            return Err(TemporalError::InvalidTemporal(raw.to_owned()));
        }

        let norm = tokens.join(" ");
        if let Some(rest) = norm.strip_prefix("since ") {
            let inner = Self::parse(rest.trim())?;
            if matches!(inner, Self::Since(_)) {
                return Err(TemporalError::InvalidTemporal(raw.to_owned()));
            }
            return Ok(Self::Since(Box::new(inner)));
        }
        if let Some(rest) = norm.strip_prefix("from ") {
            for suffix in [
                " till now",
                " until now",
                " to now",
                " until today",
                " to today",
                " onwards",
            ] {
                if let Some(inner_raw) = rest.strip_suffix(suffix) {
                    let inner = Self::parse(inner_raw.trim())?;
                    if matches!(inner, Self::Since(_)) {
                        return Err(TemporalError::InvalidTemporal(raw.to_owned()));
                    }
                    return Ok(Self::Since(Box::new(inner)));
                }
            }
        }

        if tokens.len() == 1 {
            match tokens[0] {
                "now" => return Ok(Self::Now),
                "today" => return Ok(Self::Today),
                "yesterday" => return Ok(Self::Yesterday),
                "tomorrow" => return Ok(Self::Tomorrow),
                "tonight" => return Ok(Self::Tonight),
                "overdue" => return Ok(Self::Overdue),
                "focus" => return Ok(Self::Focus),
                tok => {
                    if let Some(pod) = parse_pod(tok) {
                        return Ok(Self::PartOfDayOnly(pod));
                    }
                    if let Some(wd) = parse_weekday(tok) {
                        return Ok(Self::Weekday {
                            shift: None,
                            day: wd,
                            part: None,
                        });
                    }
                    if let Some(t) = parse_hhmm(tok) {
                        return Ok(Self::TimeOnly(t));
                    }
                    if let Some(d) = parse_iso_date(tok) {
                        return Ok(Self::ExactDate(d));
                    }
                    if let Some((y, m)) = parse_iso_month(tok) {
                        return Ok(Self::ExactMonth(y, m));
                    }
                    if let Some(y) = parse_year(tok) {
                        return Ok(Self::ExactYear(y));
                    }
                }
            }
        }

        if tokens.as_slice() == ["last", "night"] {
            return Ok(Self::LastNight);
        }
        if tokens.as_slice() == ["day", "before", "yesterday"] {
            return Ok(Self::DayBeforeYesterday);
        }
        if tokens.as_slice() == ["day", "after", "tomorrow"] {
            return Ok(Self::DayAfterTomorrow);
        }
        if tokens.as_slice() == ["week", "after", "next"] {
            return Ok(Self::Period {
                shift: RelShift::AfterNext,
                unit: PeriodUnit::Week,
            });
        }
        if tokens.as_slice() == ["weekend", "after", "next"] {
            return Ok(Self::Period {
                shift: RelShift::AfterNext,
                unit: PeriodUnit::Weekend,
            });
        }
        if tokens.as_slice() == ["month", "after", "next"] {
            return Ok(Self::Period {
                shift: RelShift::AfterNext,
                unit: PeriodUnit::Month,
            });
        }

        let (base_tokens, opt_suffix) = match tokens.split_last() {
            Some((last, rest)) if !rest.is_empty() => match parse_day_suffix(last) {
                Some(suffix) => (rest, Some(suffix)),
                None => (tokens.as_slice(), None),
            },
            _ => (tokens.as_slice(), None),
        };

        if let Some((kind, year)) = match base_tokens {
            ["christmas"] => Some((HolidayKind::Christmas, None)),
            ["christmas", "eve"] => Some((HolidayKind::ChristmasEve, None)),
            ["christmas", y] => Some((
                HolidayKind::Christmas,
                Some(parse_year(y).ok_or_else(|| TemporalError::InvalidTemporal(raw.to_owned()))?),
            )),
            ["christmas", "eve", y] => Some((
                HolidayKind::ChristmasEve,
                Some(parse_year(y).ok_or_else(|| TemporalError::InvalidTemporal(raw.to_owned()))?),
            )),
            ["new", "year"] => Some((HolidayKind::NewYear, None)),
            ["new", "year", y] => Some((
                HolidayKind::NewYear,
                Some(parse_year(y).ok_or_else(|| TemporalError::InvalidTemporal(raw.to_owned()))?),
            )),
            ["new", "years", "eve"] => Some((HolidayKind::NewYearsEve, None)),
            ["new", "years", "eve", y] => Some((
                HolidayKind::NewYearsEve,
                Some(parse_year(y).ok_or_else(|| TemporalError::InvalidTemporal(raw.to_owned()))?),
            )),
            ["valentines", "day"] => Some((HolidayKind::ValentinesDay, None)),
            ["valentines", "day", y] => Some((
                HolidayKind::ValentinesDay,
                Some(parse_year(y).ok_or_else(|| TemporalError::InvalidTemporal(raw.to_owned()))?),
            )),
            _ => None,
        } {
            return Ok(Self::Holiday {
                kind,
                year,
                suffix: opt_suffix,
            });
        }

        if tokens.len() == 2
            && let Some(d) = parse_iso_date(tokens[0])
            && let Some(t) = parse_hhmm(tokens[1])
        {
            return Ok(Self::ExactDateWithTime(d, t));
        }

        if base_tokens.len() == 2
            && base_tokens[0] == "day"
            && let Ok(dom) = base_tokens[1].parse::<i8>()
            && (1..=31).contains(&dom)
        {
            return Ok(Self::DayOfMonth {
                day: dom,
                suffix: opt_suffix,
            });
        }

        if tokens.len() == 2
            && let Some(shift) = parse_rel_shift(tokens[0])
            && let Some(unit) = parse_period_unit(tokens[1])
        {
            return Ok(Self::Period { shift, unit });
        }

        if tokens.len() == 3
            && let Ok(n) = tokens[1].parse::<u32>()
            && (1..=999).contains(&n)
            && let Some(dir) = match tokens[0] {
                "past" | "last" => Some(RollingDir::Past),
                "next" => Some(RollingDir::Next),
                "in" => Some(RollingDir::In),
                _ => None,
            }
            && let Some(unit) = parse_rolling_unit(tokens[2], dir)
        {
            return Ok(Self::Rolling {
                dir,
                amount: n,
                unit,
            });
        }

        if tokens.len() == 3
            && tokens[2] == "ago"
            && let Ok(n) = tokens[0].parse::<u32>()
            && (1..=999).contains(&n)
            && let Some(unit) = match tokens[1] {
                "day" | "days" => Some(RollingUnit::Day),
                "week" | "weeks" => Some(RollingUnit::Week),
                _ => None,
            }
        {
            return Ok(Self::Rolling {
                dir: RollingDir::Ago,
                amount: n,
                unit,
            });
        }

        if tokens.len() == 1
            && let Some(month) = parse_month_name(tokens[0])
        {
            return Ok(Self::MonthOnly { month, year: None });
        }

        if tokens.len() == 2
            && let Some(month) = parse_month_name(tokens[0])
            && let Some(y) = parse_year(tokens[1])
        {
            return Ok(Self::ExactMonth(y, month));
        }

        if (2..=3).contains(&base_tokens.len())
            && let Some(month) = parse_month_name(base_tokens[0])
            && let Ok(day) = base_tokens[1].parse::<i8>()
            && (1..=31).contains(&day)
        {
            let year = if base_tokens.len() == 3 {
                Some(
                    parse_year(base_tokens[2])
                        .ok_or_else(|| TemporalError::InvalidTemporal(raw.to_owned()))?,
                )
            } else {
                None
            };
            if Date::new(year.unwrap_or(2024), month, day).is_ok() {
                return Ok(Self::MonthDay {
                    month,
                    day,
                    year,
                    suffix: opt_suffix,
                });
            }
        }

        if (2..=3).contains(&base_tokens.len())
            && let Some(month) = parse_month_name(base_tokens[1])
            && let Ok(day) = ["st", "nd", "rd", "th"]
                .iter()
                .find_map(|suf| base_tokens[0].strip_suffix(suf))
                .unwrap_or(base_tokens[0])
                .parse::<i8>()
            && (1..=31).contains(&day)
        {
            let year = if base_tokens.len() == 3 {
                Some(
                    parse_year(base_tokens[2])
                        .ok_or_else(|| TemporalError::InvalidTemporal(raw.to_owned()))?,
                )
            } else {
                None
            };
            if Date::new(year.unwrap_or(2024), month, day).is_ok() {
                return Ok(Self::MonthDay {
                    month,
                    day,
                    year,
                    suffix: opt_suffix,
                });
            }
        }

        if let Some((suffix_tok, base_tokens)) = tokens.split_last()
            && let Some(suffix) = parse_day_suffix(suffix_tok)
        {
            match base_tokens {
                [b] => {
                    if let Some(base) = parse_day_base(b) {
                        return Ok(Self::DayNamedWithSuffix { base, suffix });
                    }
                    if let Some(wd) = parse_weekday(b) {
                        return Ok(Self::Weekday {
                            shift: None,
                            day: wd,
                            part: Some(suffix),
                        });
                    }
                }
                ["last" | "next" | "this", wd_tok] => {
                    if let Some(shift) = parse_rel_shift(base_tokens[0])
                        && let Some(wd) = parse_weekday(wd_tok)
                    {
                        return Ok(Self::Weekday {
                            shift: Some(shift),
                            day: wd,
                            part: Some(suffix),
                        });
                    }
                }
                ["day", "before", "yesterday"] => {
                    return Ok(Self::DayNamedWithSuffix {
                        base: DayBase::DayBeforeYesterday,
                        suffix,
                    });
                }
                ["day", "after", "tomorrow"] => {
                    return Ok(Self::DayNamedWithSuffix {
                        base: DayBase::DayAfterTomorrow,
                        suffix,
                    });
                }
                _ => {}
            }
        }

        if tokens.len() == 2
            && let Some(shift) = parse_rel_shift(tokens[0])
            && let Some(wd) = parse_weekday(tokens[1])
        {
            return Ok(Self::Weekday {
                shift: Some(shift),
                day: wd,
                part: None,
            });
        }

        Err(TemporalError::InvalidTemporal(raw.to_owned()))
    }

    pub fn eval(
        &self,
        now_iso: Option<&str>,
        tz: &str,
        focus_date: Option<&str>,
    ) -> Result<EvaluatedTemporal, TemporalError> {
        let now = resolve_anchor_datetime(tz, now_iso);
        self.eval_at_datetime(now, focus_date, false)
    }

    pub fn eval_zoned(
        &self,
        now: &Zoned,
        focus_date: Option<&str>,
    ) -> Result<EvaluatedTemporal, TemporalError> {
        self.eval_at_datetime(now.datetime(), focus_date, false)
    }

    pub fn eval_zoned_future(
        &self,
        now: &Zoned,
        focus_date: Option<&str>,
    ) -> Result<EvaluatedTemporal, TemporalError> {
        self.eval_at_datetime(now.datetime(), focus_date, true)
    }

    fn eval_at_datetime(
        &self,
        now: DateTime,
        focus_date: Option<&str>,
        roll_future_weekday: bool,
    ) -> Result<EvaluatedTemporal, TemporalError> {
        let today = now.date();
        let label = self.canonical_tag();

        match self {
            Self::Now => Ok(EvaluatedTemporal::Instant(format_dt(now))),
            Self::Today => Ok(EvaluatedTemporal::Date(format_date(today))),
            Self::Yesterday => Ok(EvaluatedTemporal::Date(format_date(shift_days(
                today, -1, &label,
            )?))),
            Self::Tomorrow => Ok(EvaluatedTemporal::Date(format_date(shift_days(
                today, 1, &label,
            )?))),
            Self::DayBeforeYesterday => Ok(EvaluatedTemporal::Date(format_date(shift_days(
                today, -2, &label,
            )?))),
            Self::DayAfterTomorrow => Ok(EvaluatedTemporal::Date(format_date(shift_days(
                today, 2, &label,
            )?))),
            Self::Tonight => Ok(EvaluatedTemporal::DateTimeRange {
                start: format!("{}T18:00", format_date(today)),
                end: format!("{}T23:59", format_date(today)),
            }),
            Self::LastNight => {
                let y = shift_days(today, -1, &label)?;
                Ok(EvaluatedTemporal::DateTimeRange {
                    start: format!("{}T18:00", format_date(y)),
                    end: format!("{}T23:59", format_date(y)),
                })
            }
            Self::Overdue => Ok(EvaluatedTemporal::BeforeDate(format_date(today))),
            Self::Focus => {
                let f = focus_date
                    .and_then(|s| s.get(..10))
                    .and_then(parse_iso_date)
                    .ok_or(TemporalError::MissingFocus)?;
                Ok(EvaluatedTemporal::Date(format_date(f)))
            }
            Self::Period { shift, unit } => {
                let (start, end) = eval_period(today, *shift, *unit, &label)?;
                Ok(EvaluatedTemporal::DateRange {
                    start: format_date(start),
                    end: format_date(end),
                })
            }
            Self::Rolling { dir, amount, unit } => eval_rolling(now, *dir, *amount, *unit, &label),
            Self::Weekday { shift, day, part } => {
                let mut target = resolve_weekday(today, *shift, *day, &label)?;
                if roll_future_weekday && shift.is_none() && target == today {
                    let already_past = match part {
                        Some(DaySuffix::Time(t)) => *t <= now.time(),
                        Some(DaySuffix::Part(pod)) => {
                            let end_hour = match pod {
                                PartOfDay::Morning => 12,
                                PartOfDay::Afternoon => 17,
                                PartOfDay::Evening => 21,
                                PartOfDay::Night => 24,
                            };
                            now.hour() >= end_hour
                        }
                        None => false,
                    };
                    if already_past {
                        target = shift_days(target, 7, &label)?;
                    }
                }
                eval_date_with_optional_suffix(target, *part)
            }
            Self::DayNamedWithSuffix { base, suffix } => {
                let offset = match base {
                    DayBase::Today => 0,
                    DayBase::Yesterday => -1,
                    DayBase::Tomorrow => 1,
                    DayBase::DayBeforeYesterday => -2,
                    DayBase::DayAfterTomorrow => 2,
                };
                let target = shift_days(today, offset, &label)?;
                eval_date_with_optional_suffix(target, Some(*suffix))
            }
            Self::ExactDate(d) => Ok(EvaluatedTemporal::Date(format_date(*d))),
            Self::ExactDateWithTime(d, t) => {
                Ok(EvaluatedTemporal::Instant(format_dt(d.to_datetime(*t))))
            }
            Self::ExactMonth(y, m) => {
                let start =
                    Date::new(*y, *m, 1).map_err(|_| TemporalError::Overflow(label.clone()))?;
                let end = Date::new(*y, *m, start.days_in_month())
                    .map_err(|_| TemporalError::Overflow(label.clone()))?;
                Ok(EvaluatedTemporal::DateRange {
                    start: format_date(start),
                    end: format_date(end),
                })
            }
            Self::MonthOnly { month, year } => {
                let y = year.unwrap_or(today.year());
                let start =
                    Date::new(y, *month, 1).map_err(|_| TemporalError::Overflow(label.clone()))?;
                let end = Date::new(y, *month, start.days_in_month())
                    .map_err(|_| TemporalError::Overflow(label.clone()))?;
                Ok(EvaluatedTemporal::DateRange {
                    start: format_date(start),
                    end: format_date(end),
                })
            }
            Self::ExactYear(y) => Ok(EvaluatedTemporal::DateRange {
                start: format!("{y:04}-01-01"),
                end: format!("{y:04}-12-31"),
            }),
            Self::MonthDay {
                month,
                day,
                year,
                suffix,
            } => {
                let d = resolve_month_day(today, *month, *day, *year, &label)?;
                eval_date_with_optional_suffix(d, *suffix)
            }
            Self::DayOfMonth { day, suffix } => {
                let d = resolve_day_of_month(today, *day, &label)?;
                eval_date_with_optional_suffix(d, *suffix)
            }
            Self::Holiday { kind, year, suffix } => {
                let y = year.unwrap_or(today.year());
                let (m, d) = match kind {
                    HolidayKind::Christmas => (12, 25),
                    HolidayKind::ChristmasEve => (12, 24),
                    HolidayKind::NewYear => (1, 1),
                    HolidayKind::NewYearsEve => (12, 31),
                    HolidayKind::ValentinesDay => (2, 14),
                };
                let date =
                    Date::new(y, m, d).map_err(|_| TemporalError::Overflow(label.clone()))?;
                eval_date_with_optional_suffix(date, *suffix)
            }
            Self::TimeOnly(t) => Ok(EvaluatedTemporal::Instant(format_dt(today.to_datetime(*t)))),
            Self::PartOfDayOnly(pod) => {
                eval_date_with_optional_suffix(today, Some(DaySuffix::Part(*pod)))
            }
            Self::Since(inner) => {
                let mut adjusted = (**inner).clone();
                match &adjusted {
                    Self::MonthOnly { month, year: None } if *month > today.month() => {
                        adjusted = adjusted.with_year(today.year() - 1);
                    }
                    Self::MonthDay { year: None, .. } | Self::Holiday { year: None, .. } => {
                        if let Ok(eval) = adjusted.eval_at_datetime(now, focus_date, false)
                            && let Some(d) = match eval {
                                EvaluatedTemporal::Date(s)
                                | EvaluatedTemporal::Instant(s)
                                | EvaluatedTemporal::BeforeDate(s) => s,
                                EvaluatedTemporal::DateRange { start, .. }
                                | EvaluatedTemporal::DateTimeRange { start, .. } => start,
                            }
                            .get(..10)
                            .and_then(parse_iso_date)
                            && d > today
                        {
                            adjusted = adjusted.with_year(today.year() - 1);
                        }
                    }
                    Self::Weekday {
                        shift: None,
                        day,
                        part,
                    } => {
                        let target = resolve_weekday(today, None, *day, &label)?;
                        if target > today {
                            adjusted = Self::Weekday {
                                shift: Some(RelShift::Last),
                                day: *day,
                                part: *part,
                            };
                        }
                    }
                    _ => {}
                }
                let anchor = adjusted.eval_at_datetime(now, focus_date, false)?;
                let start_s = match anchor {
                    EvaluatedTemporal::Date(s)
                    | EvaluatedTemporal::Instant(s)
                    | EvaluatedTemporal::BeforeDate(s) => s,
                    EvaluatedTemporal::DateRange { start, .. }
                    | EvaluatedTemporal::DateTimeRange { start, .. } => start,
                };
                let start = start_s
                    .get(..10)
                    .and_then(parse_iso_date)
                    .ok_or_else(|| TemporalError::InvalidTemporal(label.clone()))?;
                let end = if start > today { start } else { today };
                Ok(EvaluatedTemporal::DateRange {
                    start: format_date(start),
                    end: format_date(end),
                })
            }
        }
    }

    fn canonical_tag(&self) -> String {
        format!("{self:?}")
    }

    #[must_use]
    pub fn with_year(self, target_year: i16) -> Self {
        match self {
            Self::MonthOnly { month, .. } => Self::MonthOnly {
                month,
                year: Some(target_year),
            },
            Self::MonthDay {
                month, day, suffix, ..
            } => Self::MonthDay {
                month,
                day,
                year: Some(target_year),
                suffix,
            },
            Self::Holiday { kind, suffix, .. } => Self::Holiday {
                kind,
                year: Some(target_year),
                suffix,
            },
            other => other,
        }
    }

    #[must_use]
    pub fn is_subday(&self) -> bool {
        matches!(
            self,
            Self::Tonight
                | Self::LastNight
                | Self::TimeOnly(_)
                | Self::PartOfDayOnly(_)
                | Self::ExactDateWithTime(_, _)
                | Self::DayNamedWithSuffix { .. }
                | Self::Weekday { part: Some(_), .. }
                | Self::MonthDay {
                    suffix: Some(_),
                    ..
                }
                | Self::DayOfMonth {
                    suffix: Some(_),
                    ..
                }
                | Self::Holiday {
                    suffix: Some(_),
                    ..
                }
                | Self::Rolling {
                    unit: RollingUnit::Minute | RollingUnit::Hour,
                    ..
                }
        )
    }
}

impl IntervalSpec {
    pub fn parse(raw: &str) -> Result<Self, TemporalError> {
        let s = raw.trim().to_ascii_lowercase();
        let tokens: Vec<&str> = s.split_whitespace().collect();
        if tokens.len() != 2 {
            return Err(TemporalError::InvalidInterval(raw.to_owned()));
        }
        let signed_amount = tokens[0]
            .parse::<i64>()
            .map_err(|_| TemporalError::InvalidInterval(raw.to_owned()))?;
        if signed_amount == 0 || signed_amount.unsigned_abs() > 999 {
            return Err(TemporalError::InvalidInterval(raw.to_owned()));
        }
        let unit = match tokens[1] {
            "minute" | "minutes" => IntervalUnit::Minute,
            "hour" | "hours" => IntervalUnit::Hour,
            "day" | "days" => IntervalUnit::Day,
            "week" | "weeks" => IntervalUnit::Week,
            _ => return Err(TemporalError::InvalidInterval(raw.to_owned())),
        };
        Ok(Self {
            signed_amount,
            unit,
        })
    }

    #[must_use]
    pub fn total_minutes(self) -> i64 {
        let mult = match self.unit {
            IntervalUnit::Minute => 1,
            IntervalUnit::Hour => 60,
            IntervalUnit::Day => 24 * 60,
            IntervalUnit::Week => 7 * 24 * 60,
        };
        self.signed_amount * mult
    }
}

#[must_use]
pub fn weekday_name_of(date_iso: &str) -> Option<&'static str> {
    let d = parse_iso_date(date_iso.get(..10)?)?;
    Some(match d.weekday() {
        Weekday::Monday => "Monday",
        Weekday::Tuesday => "Tuesday",
        Weekday::Wednesday => "Wednesday",
        Weekday::Thursday => "Thursday",
        Weekday::Friday => "Friday",
        Weekday::Saturday => "Saturday",
        Weekday::Sunday => "Sunday",
    })
}

pub fn apply_interval_shift(
    base_iso: &str,
    interval: IntervalSpec,
) -> Result<String, TemporalError> {
    let trimmed = base_iso.trim();
    if let Some((day_part, time_part)) = trimmed.split_once('T')
        && let Some(d) = parse_iso_date(day_part)
        && let Some(t) = parse_hhmm(time_part.get(..5).unwrap_or(time_part))
    {
        let dt = d.to_datetime(t);
        let shifted = dt
            .checked_add(interval.total_minutes().minutes())
            .map_err(|_| TemporalError::Overflow(trimmed.to_owned()))?;
        return Ok(format_dt(shifted));
    }
    if let Some(d) = parse_iso_date(trimmed) {
        let mins = interval.total_minutes();
        if mins % (24 * 60) == 0 {
            let shifted = d
                .checked_add((mins / (24 * 60)).days())
                .map_err(|_| TemporalError::Overflow(trimmed.to_owned()))?;
            return Ok(format_date(shifted));
        }
        let dt = d.to_datetime(Time::constant(9, 0, 0, 0));
        let shifted = dt
            .checked_add(mins.minutes())
            .map_err(|_| TemporalError::Overflow(trimmed.to_owned()))?;
        return Ok(format_dt(shifted));
    }
    Err(TemporalError::InvalidTemporal(trimmed.to_owned()))
}

/// Emits GBNF rules defining `temporal-lit` and `interval-lit` matching [`TemporalSpec`] and [`IntervalSpec`].
#[must_use]
pub fn gbnf_temporal_rules() -> String {
    gbnf_temporal_rules_with_nums(&[])
}

#[must_use]
pub fn gbnf_temporal_rules_with_nums(nums: &[String]) -> String {
    let mut grounded: Vec<String> = nums
        .iter()
        .filter(|n| !n.contains('.') && n.parse::<u32>().is_ok_and(|v| (1..=999).contains(&v)))
        .map(|n| format!("\"{n}\""))
        .collect();
    let grounded_years: Vec<String> = nums
        .iter()
        .filter(|n| n.len() == 4 && n.parse::<u16>().is_ok_and(|y| (1900..=2099).contains(&y)))
        .map(|n| format!("\"{n}\""))
        .collect();
    let has_grounded = !grounded.is_empty();
    let has_year = !grounded_years.is_empty();
    if !has_grounded {
        grounded.push("\"1\"".to_owned());
    }
    let temporal_num_rule = format!("temporal-num ::= {}", grounded.join(" | "));
    let temporal_year_rule =
        has_year.then(|| format!("temporal-year ::= {}", grounded_years.join(" | ")));
    let temporal_body = if has_grounded {
        r#"temporal-body ::= "now" | "today" | "yesterday" | "tomorrow" | "day before yesterday" | "day after tomorrow" | "tonight" | "last night" | "overdue" | "focus" | temporal-period | temporal-rolling | temporal-since | temporal-in-future | temporal-weekday | temporal-day-suffix | temporal-exact | temporal-holiday | temporal-pod | temporal-hhmm"#
    } else {
        r#"temporal-body ::= "now" | "today" | "yesterday" | "tomorrow" | "day before yesterday" | "day after tomorrow" | "tonight" | "last night" | "overdue" | "focus" | temporal-period | temporal-since | temporal-weekday | temporal-day-suffix | temporal-exact | temporal-holiday | temporal-pod | temporal-hhmm"#
    };
    let at_temporal_lit = if has_grounded {
        r#"at-temporal-lit ::= "'" (temporal-body | temporal-in-future) "'""#
    } else {
        r#"at-temporal-lit ::= "'" temporal-body "'""#
    };
    let mut lines = vec![
        r#"temporal-lit ::= "'" temporal-body "'""#,
        at_temporal_lit,
        r#"temporal-point-lit ::= "'" temporal-point-body "'""#,
        r#"interval-lit ::= "interval '" "-"? temporal-num " " interval-unit "'""#,
        r#"interval-unit ::= "minute" | "minutes" | "hour" | "hours" | "day" | "days" | "week" | "weeks""#,
        temporal_body,
        if nums.is_empty() {
            r#"temporal-point-body ::= "today" | "yesterday" | "tomorrow" | "day before yesterday" | "day after tomorrow" | temporal-weekday | temporal-day-suffix | temporal-undated | temporal-holiday | temporal-pod | temporal-hhmm"#
        } else {
            r#"temporal-point-body ::= "today" | "yesterday" | "tomorrow" | "day before yesterday" | "day after tomorrow" | temporal-weekday | temporal-day-suffix | temporal-exact | temporal-holiday | temporal-pod | temporal-hhmm"#
        },
        r#"temporal-period ::= ("this" | "last" | "next") " " ("week" | "weekend" | "month" | "year") | ("week" | "weekend" | "month") " after next""#,
        if has_year {
            r#"temporal-since ::= "since " (temporal-month-name (" " temporal-year)? | temporal-exact | temporal-weekday | temporal-period)"#
        } else {
            r#"temporal-since ::= "since " (temporal-month-name | temporal-exact | temporal-weekday | temporal-period)"#
        },
    ];
    if has_grounded {
        lines.push(
            r#"temporal-rolling ::= ("past" | "last" | "next") " " temporal-num " " ("days" | "weeks" | "months") | temporal-num " " ("day" | "days" | "week" | "weeks") " ago""#,
        );
        lines.push(
            r#"temporal-in-future ::= "in " temporal-num " " ("minute" | "minutes" | "hour" | "hours" | "day" | "days")"#,
        );
    }
    lines.push(&temporal_num_rule);
    lines.extend([
        r#"temporal-wd-name ::= "monday" | "tuesday" | "wednesday" | "thursday" | "friday" | "saturday" | "sunday""#,
        r#"temporal-weekday ::= (("last" | "this" | "next") " ")? temporal-wd-name (" " (temporal-pod | temporal-hhmm))?"#,
        r#"temporal-day-base ::= "today" | "yesterday" | "tomorrow" | "day before yesterday" | "day after tomorrow""#,
        r#"temporal-day-suffix ::= temporal-day-base " " (temporal-pod | temporal-hhmm)"#,
        r#"temporal-pod ::= "morning" | "afternoon" | "evening" | "night""#,
        r#"temporal-hhmm ::= ([01] [0-9] | "2" [0-3]) ":" [0-5] [0-9]"#,
    ]);
    if let Some(rule) = &temporal_year_rule {
        lines.push(rule);
    }
    lines.extend([
        r#"temporal-mm ::= "0" [1-9] | "1" [0-2]"#,
        r#"temporal-dd ::= "0" [1-9] | [12] [0-9] | "3" [01]"#,
        r#"temporal-month-name ::= "january" | "february" | "march" | "april" | "may" | "june" | "july" | "august" | "september" | "october" | "november" | "december""#,
        r#"temporal-day-int ::= [1-9] | [12] [0-9] | "3" [01]"#,
    ]);
    if has_year {
        lines.extend([
            r#"temporal-exact ::= temporal-year "-" temporal-mm "-" temporal-dd (" " temporal-hhmm)? | temporal-undated"#,
            r#"temporal-undated ::= temporal-year "-" temporal-mm | temporal-year | temporal-month-name (" " temporal-year)? | temporal-month-name " " temporal-day-int (" " temporal-year)? (" " (temporal-pod | temporal-hhmm))? | "day " temporal-day-int (" " (temporal-pod | temporal-hhmm))?"#,
            r#"temporal-holiday ::= ("christmas eve" | "christmas" | "new year" | "new years eve" | "valentines day") (" " temporal-year)? (" " (temporal-pod | temporal-hhmm))?"#,
        ]);
    } else {
        lines.extend([
            r#"temporal-exact ::= temporal-undated"#,
            r#"temporal-undated ::= temporal-month-name (" " temporal-day-int (" " (temporal-pod | temporal-hhmm))?)? | "day " temporal-day-int (" " (temporal-pod | temporal-hhmm))?"#,
            r#"temporal-holiday ::= ("christmas eve" | "christmas" | "new year" | "new years eve" | "valentines day") (" " (temporal-pod | temporal-hhmm))?"#,
        ]);
    }
    lines.join("\n")
}

fn eval_date_with_optional_suffix(
    target: Date,
    suffix: Option<DaySuffix>,
) -> Result<EvaluatedTemporal, TemporalError> {
    match suffix {
        None => Ok(EvaluatedTemporal::Date(format_date(target))),
        Some(DaySuffix::Time(t)) => {
            Ok(EvaluatedTemporal::Instant(format_dt(target.to_datetime(t))))
        }
        Some(DaySuffix::Part(pod)) => {
            let (start_h, end_h, end_m) = match pod {
                PartOfDay::Morning => (6, 12, 0),
                PartOfDay::Afternoon => (12, 17, 0),
                PartOfDay::Evening => (17, 21, 0),
                PartOfDay::Night => (20, 23, 59),
            };
            let d_str = format_date(target);
            Ok(EvaluatedTemporal::DateTimeRange {
                start: format!("{d_str}T{start_h:02}:00"),
                end: format!("{d_str}T{end_h:02}:{end_m:02}"),
            })
        }
    }
}

fn eval_period(
    today: Date,
    shift: RelShift,
    unit: PeriodUnit,
    label: &str,
) -> Result<(Date, Date), TemporalError> {
    let shift_weeks = match shift {
        RelShift::This => 0,
        RelShift::Last => -1,
        RelShift::Next => 1,
        RelShift::AfterNext => 2,
    };
    match unit {
        PeriodUnit::Week => {
            let days_from_mon = i64::from(today.weekday().to_monday_zero_offset());
            let mon = shift_days(today, -days_from_mon + shift_weeks * 7, label)?;
            let sun = shift_days(mon, 6, label)?;
            Ok((mon, sun))
        }
        PeriodUnit::Weekend => {
            let days_from_mon = i64::from(today.weekday().to_monday_zero_offset());
            let mon = shift_days(today, -days_from_mon + shift_weeks * 7, label)?;
            let sat = shift_days(mon, 5, label)?;
            let sun = shift_days(mon, 6, label)?;
            Ok((sat, sun))
        }
        PeriodUnit::Month => {
            let total_months = i32::from(today.year()) * 12
                + i32::from(today.month() - 1)
                + match shift {
                    RelShift::This => 0,
                    RelShift::Last => -1,
                    RelShift::Next => 1,
                    RelShift::AfterNext => 2,
                };
            let y = i16::try_from(total_months.div_euclid(12))
                .map_err(|_| TemporalError::Overflow(label.to_owned()))?;
            let m = i8::try_from(total_months.rem_euclid(12) + 1)
                .map_err(|_| TemporalError::Overflow(label.to_owned()))?;
            let start =
                Date::new(y, m, 1).map_err(|_| TemporalError::Overflow(label.to_owned()))?;
            let end = Date::new(y, m, start.days_in_month())
                .map_err(|_| TemporalError::Overflow(label.to_owned()))?;
            Ok((start, end))
        }
        PeriodUnit::Year => {
            let y = today.year()
                + match shift {
                    RelShift::This => 0,
                    RelShift::Last => -1,
                    RelShift::Next => 1,
                    RelShift::AfterNext => 2,
                };
            let start =
                Date::new(y, 1, 1).map_err(|_| TemporalError::Overflow(label.to_owned()))?;
            let end =
                Date::new(y, 12, 31).map_err(|_| TemporalError::Overflow(label.to_owned()))?;
            Ok((start, end))
        }
    }
}

fn eval_rolling(
    now: DateTime,
    dir: RollingDir,
    amount: u32,
    unit: RollingUnit,
    label: &str,
) -> Result<EvaluatedTemporal, TemporalError> {
    let today = now.date();
    let n = i64::from(amount);
    match dir {
        RollingDir::Past => match unit {
            RollingUnit::Day => {
                let start = shift_days(today, -(n - 1), label)?;
                Ok(EvaluatedTemporal::DateRange {
                    start: format_date(start),
                    end: format_date(today),
                })
            }
            RollingUnit::Week => {
                let start = shift_days(today, -(n * 7 - 1), label)?;
                Ok(EvaluatedTemporal::DateRange {
                    start: format_date(start),
                    end: format_date(today),
                })
            }
            RollingUnit::Month => {
                let start = today
                    .checked_add((-n).months())
                    .map_err(|_| TemporalError::Overflow(label.to_owned()))?;
                Ok(EvaluatedTemporal::DateRange {
                    start: format_date(start),
                    end: format_date(today),
                })
            }
            RollingUnit::Minute | RollingUnit::Hour => {
                Err(TemporalError::InvalidTemporal(label.to_owned()))
            }
        },
        RollingDir::Next => match unit {
            RollingUnit::Day => {
                let end = shift_days(today, n - 1, label)?;
                Ok(EvaluatedTemporal::DateRange {
                    start: format_date(today),
                    end: format_date(end),
                })
            }
            RollingUnit::Week => {
                let end = shift_days(today, n * 7 - 1, label)?;
                Ok(EvaluatedTemporal::DateRange {
                    start: format_date(today),
                    end: format_date(end),
                })
            }
            RollingUnit::Month => {
                let end = today
                    .checked_add(n.months())
                    .map_err(|_| TemporalError::Overflow(label.to_owned()))?;
                Ok(EvaluatedTemporal::DateRange {
                    start: format_date(today),
                    end: format_date(end),
                })
            }
            RollingUnit::Minute | RollingUnit::Hour => {
                Err(TemporalError::InvalidTemporal(label.to_owned()))
            }
        },
        RollingDir::In => match unit {
            RollingUnit::Minute => {
                let dt = now
                    .checked_add(n.minutes())
                    .map_err(|_| TemporalError::Overflow(label.to_owned()))?;
                Ok(EvaluatedTemporal::Instant(format_dt(dt)))
            }
            RollingUnit::Hour => {
                let dt = now
                    .checked_add(n.hours())
                    .map_err(|_| TemporalError::Overflow(label.to_owned()))?;
                Ok(EvaluatedTemporal::Instant(format_dt(dt)))
            }
            RollingUnit::Day => Ok(EvaluatedTemporal::Date(format_date(shift_days(
                today, n, label,
            )?))),
            RollingUnit::Week => Ok(EvaluatedTemporal::Date(format_date(shift_days(
                today,
                n * 7,
                label,
            )?))),
            RollingUnit::Month => {
                let d = today
                    .checked_add(n.months())
                    .map_err(|_| TemporalError::Overflow(label.to_owned()))?;
                Ok(EvaluatedTemporal::Date(format_date(d)))
            }
        },
        RollingDir::Ago => match unit {
            RollingUnit::Day => Ok(EvaluatedTemporal::Date(format_date(shift_days(
                today, -n, label,
            )?))),
            RollingUnit::Week => Ok(EvaluatedTemporal::Date(format_date(shift_days(
                today,
                -n * 7,
                label,
            )?))),
            _ => Err(TemporalError::InvalidTemporal(label.to_owned())),
        },
    }
}

fn resolve_weekday(
    today: Date,
    shift: Option<RelShift>,
    day: Weekday,
    label: &str,
) -> Result<Date, TemporalError> {
    let today_idx = i64::from(today.weekday().to_monday_zero_offset());
    let target_idx = i64::from(day.to_monday_zero_offset());
    let offset = match shift {
        None | Some(RelShift::This) => (target_idx - today_idx).rem_euclid(7),
        Some(RelShift::Last) => {
            let back = (today_idx - target_idx).rem_euclid(7);
            if back == 0 { -7 } else { -back }
        }
        Some(RelShift::Next) => {
            let mon_this = -today_idx;
            mon_this + 7 + target_idx
        }
        Some(RelShift::AfterNext) => {
            let mon_this = -today_idx;
            mon_this + 14 + target_idx
        }
    };
    shift_days(today, offset, label)
}

fn resolve_month_day(
    today: Date,
    month: i8,
    day: i8,
    explicit_year: Option<i16>,
    label: &str,
) -> Result<Date, TemporalError> {
    if let Some(y) = explicit_year {
        return Date::new(y, month, day).map_err(|_| TemporalError::Overflow(label.to_owned()));
    }
    let this_year = Date::new(today.year(), month, day)
        .map_err(|_| TemporalError::Overflow(label.to_owned()))?;
    Ok(this_year)
}

fn resolve_day_of_month(today: Date, dom: i8, label: &str) -> Result<Date, TemporalError> {
    if let Ok(d) = Date::new(today.year(), today.month(), dom)
        && d >= today
    {
        return Ok(d);
    }
    let next_m = if today.month() == 12 {
        (today.year() + 1, 1)
    } else {
        (today.year(), today.month() + 1)
    };
    Date::new(next_m.0, next_m.1, dom).map_err(|_| TemporalError::Overflow(label.to_owned()))
}

fn shift_days(date: Date, days: i64, label: &str) -> Result<Date, TemporalError> {
    date.checked_add(days.days())
        .map_err(|_| TemporalError::Overflow(label.to_owned()))
}

fn format_date(d: Date) -> String {
    format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day())
}

fn format_dt(dt: DateTime) -> String {
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}",
        dt.year(),
        dt.month(),
        dt.day(),
        dt.hour(),
        dt.minute()
    )
}

fn resolve_anchor_datetime(tz: &str, now_iso: Option<&str>) -> DateTime {
    let zone = jiff::tz::TimeZone::get(tz).unwrap_or(jiff::tz::TimeZone::UTC);
    if let Some(raw) = now_iso.map(str::trim) {
        if let Ok(z) = raw.parse::<Zoned>() {
            return z.with_time_zone(zone).datetime();
        }
        if let Ok(ts) = raw.parse::<jiff::Timestamp>() {
            return ts.to_zoned(zone).datetime();
        }
        if let Ok(dt) = raw.parse::<DateTime>() {
            return dt;
        }
        if raw.len() == 10
            && let Some(d) = parse_iso_date(raw)
        {
            return d.to_datetime(Time::constant(0, 0, 0, 0));
        }
    }
    jiff::Timestamp::now().to_zoned(zone).datetime()
}

fn parse_rel_shift(s: &str) -> Option<RelShift> {
    match s {
        "this" => Some(RelShift::This),
        "last" => Some(RelShift::Last),
        "next" => Some(RelShift::Next),
        _ => None,
    }
}

fn parse_period_unit(s: &str) -> Option<PeriodUnit> {
    match s {
        "week" => Some(PeriodUnit::Week),
        "weekend" => Some(PeriodUnit::Weekend),
        "month" => Some(PeriodUnit::Month),
        "year" => Some(PeriodUnit::Year),
        _ => None,
    }
}

fn parse_rolling_unit(s: &str, dir: RollingDir) -> Option<RollingUnit> {
    match (dir, s) {
        (RollingDir::In, "minute" | "minutes") => Some(RollingUnit::Minute),
        (RollingDir::In, "hour" | "hours") => Some(RollingUnit::Hour),
        (RollingDir::In, "day" | "days") => Some(RollingUnit::Day),
        (_, "days") => Some(RollingUnit::Day),
        (_, "weeks") => Some(RollingUnit::Week),
        (_, "months") => Some(RollingUnit::Month),
        _ => None,
    }
}

fn parse_day_base(s: &str) -> Option<DayBase> {
    match s {
        "today" => Some(DayBase::Today),
        "yesterday" => Some(DayBase::Yesterday),
        "tomorrow" => Some(DayBase::Tomorrow),
        _ => None,
    }
}

fn parse_weekday(s: &str) -> Option<Weekday> {
    match s {
        "monday" => Some(Weekday::Monday),
        "tuesday" => Some(Weekday::Tuesday),
        "wednesday" => Some(Weekday::Wednesday),
        "thursday" => Some(Weekday::Thursday),
        "friday" => Some(Weekday::Friday),
        "saturday" => Some(Weekday::Saturday),
        "sunday" => Some(Weekday::Sunday),
        _ => None,
    }
}

fn parse_pod(s: &str) -> Option<PartOfDay> {
    match s {
        "morning" => Some(PartOfDay::Morning),
        "afternoon" => Some(PartOfDay::Afternoon),
        "evening" => Some(PartOfDay::Evening),
        "night" => Some(PartOfDay::Night),
        _ => None,
    }
}

fn parse_day_suffix(s: &str) -> Option<DaySuffix> {
    if let Some(pod) = parse_pod(s) {
        return Some(DaySuffix::Part(pod));
    }
    parse_hhmm(s).map(DaySuffix::Time)
}

fn parse_hhmm(s: &str) -> Option<Time> {
    let (h, m) = s.split_once(':')?;
    if h.len() != 2 || m.len() != 2 {
        return None;
    }
    let hh = h.parse::<i8>().ok()?;
    let mm = m.parse::<i8>().ok()?;
    Time::new(hh, mm, 0, 0).ok()
}

fn parse_iso_date(s: &str) -> Option<Date> {
    let parts: Vec<&str> = s.split('-').collect();
    if parts.len() != 3 || parts[0].len() != 4 || parts[1].len() != 2 || parts[2].len() != 2 {
        return None;
    }
    let y = parts[0].parse::<i16>().ok()?;
    let m = parts[1].parse::<i8>().ok()?;
    let d = parts[2].parse::<i8>().ok()?;
    Date::new(y, m, d).ok()
}

fn parse_iso_month(s: &str) -> Option<(i16, i8)> {
    let (ys, ms) = s.split_once('-')?;
    if ys.len() != 4 || ms.len() != 2 {
        return None;
    }
    let y = ys.parse::<i16>().ok()?;
    let m = ms.parse::<i8>().ok()?;
    if (1..=12).contains(&m) {
        Some((y, m))
    } else {
        None
    }
}

fn parse_year(s: &str) -> Option<i16> {
    if s.len() != 4 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let y = s.parse::<i16>().ok()?;
    if (1900..=2099).contains(&y) {
        Some(y)
    } else {
        None
    }
}

pub(crate) fn parse_month_name(s: &str) -> Option<i8> {
    match s {
        "january" | "jan" => Some(1),
        "february" | "feb" => Some(2),
        "march" | "mar" => Some(3),
        "april" | "apr" => Some(4),
        "may" => Some(5),
        "june" | "jun" => Some(6),
        "july" | "jul" => Some(7),
        "august" | "aug" => Some(8),
        "september" | "sep" | "sept" => Some(9),
        "october" | "oct" => Some(10),
        "november" | "nov" => Some(11),
        "december" | "dec" => Some(12),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round5_temporal_table_evaluates_exact_calendar_dates() {
        let now = Some("2026-12-17T09:00:00");
        let tz = "Asia/Kolkata";

        let cases = [
            (
                "overdue",
                EvaluatedTemporal::BeforeDate("2026-12-17".into()),
            ),
            ("last monday", EvaluatedTemporal::Date("2026-12-14".into())),
            ("last tuesday", EvaluatedTemporal::Date("2026-12-15".into())),
            (
                "monday morning",
                EvaluatedTemporal::DateTimeRange {
                    start: "2026-12-21T06:00".into(),
                    end: "2026-12-21T12:00".into(),
                },
            ),
            (
                "this year",
                EvaluatedTemporal::DateRange {
                    start: "2026-01-01".into(),
                    end: "2026-12-31".into(),
                },
            ),
            (
                "last month",
                EvaluatedTemporal::DateRange {
                    start: "2026-11-01".into(),
                    end: "2026-11-30".into(),
                },
            ),
            ("yesterday", EvaluatedTemporal::Date("2026-12-16".into())),
            (
                "day after tomorrow",
                EvaluatedTemporal::Date("2026-12-19".into()),
            ),
            (
                "day before yesterday",
                EvaluatedTemporal::Date("2026-12-15".into()),
            ),
            (
                "tomorrow 20:00",
                EvaluatedTemporal::Instant("2026-12-18T20:00".into()),
            ),
            (
                "tomorrow 14:30",
                EvaluatedTemporal::Instant("2026-12-18T14:30".into()),
            ),
            ("day 22", EvaluatedTemporal::Date("2026-12-22".into())),
            (
                "this week",
                EvaluatedTemporal::DateRange {
                    start: "2026-12-14".into(),
                    end: "2026-12-20".into(),
                },
            ),
            (
                "past 7 days",
                EvaluatedTemporal::DateRange {
                    start: "2026-12-11".into(),
                    end: "2026-12-17".into(),
                },
            ),
            (
                "friday 15:00",
                EvaluatedTemporal::Instant("2026-12-18T15:00".into()),
            ),
            ("christmas", EvaluatedTemporal::Date("2026-12-25".into())),
            (
                "in 2 hours",
                EvaluatedTemporal::Instant("2026-12-17T11:00".into()),
            ),
        ];

        for (expr, expected) in cases {
            let parsed = TemporalSpec::parse(expr).unwrap_or_else(|e| panic!("{expr}: {e}"));
            let evaluated = parsed
                .eval(now, tz, None)
                .unwrap_or_else(|e| panic!("{expr}: {e}"));
            assert_eq!(evaluated, expected, "{expr}");
        }
        assert_eq!(weekday_name_of("2026-12-25"), Some("Friday"));
        assert_eq!(IntervalSpec::parse("2 hours").unwrap().total_minutes(), 120);
        assert_eq!(
            IntervalSpec::parse("-30 minutes").unwrap().total_minutes(),
            -30
        );
    }

    #[test]
    fn suffix_on_holidays_month_days_and_day_of_month_preserves_time() {
        let now = Some("2026-12-23T10:00:00");
        let tz = "Asia/Kolkata";
        for (expr, expected) in [
            (
                "new year 13:00",
                EvaluatedTemporal::Instant("2026-01-01T13:00".into()),
            ),
            (
                "new year 2027 19:00",
                EvaluatedTemporal::Instant("2027-01-01T19:00".into()),
            ),
            (
                "january 8 12:00",
                EvaluatedTemporal::Instant("2026-01-08T12:00".into()),
            ),
            (
                "january 8 afternoon",
                EvaluatedTemporal::DateTimeRange {
                    start: "2026-01-08T12:00".into(),
                    end: "2026-01-08T17:00".into(),
                },
            ),
            (
                "day 8 12:00",
                EvaluatedTemporal::Instant("2027-01-08T12:00".into()),
            ),
            (
                "15 january 09:00",
                EvaluatedTemporal::Instant("2026-01-15T09:00".into()),
            ),
            (
                "15th january 2027 09:00",
                EvaluatedTemporal::Instant("2027-01-15T09:00".into()),
            ),
            (
                "weekend after next",
                EvaluatedTemporal::DateRange {
                    start: "2027-01-09".into(),
                    end: "2027-01-10".into(),
                },
            ),
        ] {
            let parsed = TemporalSpec::parse(expr).unwrap_or_else(|e| panic!("{expr}: {e}"));
            if expr != "weekend after next" {
                assert!(parsed.is_subday(), "{expr}");
            }
            assert_eq!(parsed.eval(now, tz, None).unwrap(), expected, "{expr}");
        }
        let rolled = TemporalSpec::parse("new year 19:00")
            .unwrap()
            .with_year(2027)
            .eval(now, tz, None)
            .unwrap();
        assert_eq!(
            rolled,
            EvaluatedTemporal::Instant("2027-01-01T19:00".into())
        );
        let rules = gbnf_temporal_rules_with_nums(&["2026".to_owned()]);
        assert!(
            rules.contains(r#"temporal-month-name (" " temporal-year)?"#),
            "{rules}"
        );
        assert!(rules.contains(r#"("week" | "weekend" | "month") " after next""#));
    }

    #[test]
    fn zoned_relative_times_and_future_weekday_rollover_in_ist() {
        let eve: Zoned = "2026-12-26T18:29:00+05:30[Asia/Kolkata]".parse().unwrap();
        assert_eq!(
            TemporalSpec::parse("in 2 hours")
                .unwrap()
                .eval_zoned(&eve, None)
                .unwrap(),
            EvaluatedTemporal::Instant("2026-12-26T20:29".into())
        );
        assert_eq!(
            TemporalSpec::parse("saturday 08:00")
                .unwrap()
                .eval_zoned_future(&eve, None)
                .unwrap(),
            EvaluatedTemporal::Instant("2027-01-02T08:00".into())
        );
        let early: Zoned = "2026-12-26T02:00:00+05:30[Asia/Kolkata]".parse().unwrap();
        assert_eq!(
            TemporalSpec::parse("in 2 hours")
                .unwrap()
                .eval_zoned(&early, None)
                .unwrap(),
            EvaluatedTemporal::Instant("2026-12-26T04:00".into())
        );
        assert_eq!(
            TemporalSpec::parse("today")
                .unwrap()
                .eval_zoned(&early, None)
                .unwrap(),
            EvaluatedTemporal::Date("2026-12-26".into())
        );
        assert_eq!(
            TemporalSpec::parse("in 2 hours")
                .unwrap()
                .eval(Some("2026-12-26T12:59:00Z"), "Asia/Kolkata", None)
                .unwrap(),
            EvaluatedTemporal::Instant("2026-12-26T20:29".into())
        );
    }

    #[test]
    fn since_and_last_n_months_parse_eval_and_gbnf() {
        let dec: Zoned = "2026-12-26T10:00:00+05:30[Asia/Kolkata]".parse().unwrap();
        assert_eq!(
            TemporalSpec::parse("since november")
                .unwrap()
                .eval_zoned(&dec, None)
                .unwrap(),
            EvaluatedTemporal::DateRange {
                start: "2026-11-01".into(),
                end: "2026-12-26".into(),
            }
        );
        let feb: Zoned = "2026-02-15T10:00:00+05:30[Asia/Kolkata]".parse().unwrap();
        assert_eq!(
            TemporalSpec::parse("since march")
                .unwrap()
                .eval_zoned(&feb, None)
                .unwrap(),
            EvaluatedTemporal::DateRange {
                start: "2025-03-01".into(),
                end: "2026-02-15".into(),
            }
        );
        assert_eq!(
            TemporalSpec::parse("last 3 months")
                .unwrap()
                .eval_zoned(&dec, None)
                .unwrap(),
            EvaluatedTemporal::DateRange {
                start: "2026-09-26".into(),
                end: "2026-12-26".into(),
            }
        );
        let rules = gbnf_temporal_rules_with_nums(&["3".to_owned()]);
        assert!(rules.contains("temporal-since ::="), "{rules}");
        assert!(
            rules.contains(r#"("past" | "last" | "next") " " temporal-num"#),
            "{rules}"
        );
    }

    #[test]
    fn from_ranges_parse_as_since() {
        let dec: Zoned = "2026-12-26T10:00:00+05:30[Asia/Kolkata]".parse().unwrap();
        for phrase in [
            "from november till now",
            "from november until now",
            "from november to now",
            "from november until today",
            "from november to today",
            "from november onwards",
        ] {
            let parsed = TemporalSpec::parse(phrase).unwrap_or_else(|e| panic!("{phrase}: {e}"));
            assert!(
                matches!(parsed, TemporalSpec::Since(_)),
                "{phrase}: {parsed:?}"
            );
            assert_eq!(
                parsed.eval_zoned(&dec, None).unwrap(),
                EvaluatedTemporal::DateRange {
                    start: "2026-11-01".into(),
                    end: "2026-12-26".into(),
                },
                "{phrase}"
            );
        }
    }
}
