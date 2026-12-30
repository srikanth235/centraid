//! The figures behind a graph: one bounded read for a view of Health, two for a view of Money, and
//! never one for each bar.

use centraid_domain::apps::entity;
use centraid_domain::apps::health::{self, DayTotalRow};
use centraid_domain::apps::money::{self, report};
use centraid_domain::civil::shift_day;
use centraid_domain::read::Args;

use super::say::{self, Context, Days, days_between, grouped, last_of_month};
use super::{Piece, Reads, phrase};
use crate::words::{self, fill};

const DAY_BARS: i64 = 31;
const WEEK_BARS: usize = 13;
const MONTH_BARS: i64 = 12;

pub(super) const DRAWN: [&str; 4] = ["sleep_min", "steps", "active_energy_kcal", "exercise_min"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ground {
    Night,
    Rose,
    Navy,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Bar {
    pub label: String,
    pub height: Option<f32>,
    pub bright: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Span {
    Week,
    Month,
    Year,
}

impl Span {
    pub const ALL: [Self; 3] = [Self::Week, Self::Month, Self::Year];
}

#[derive(Debug, Clone, PartialEq)]
pub struct Graph {
    pub ground: Ground,
    pub figure: String,
    pub caption: String,
    pub bars: Vec<Bar>,
    pub average: Option<f32>,
    pub spoken: String,
    pub days: Days,
    pub span: Option<Span>,
    pub earlier: Option<Days>,
    pub later: Option<Days>,
    pub spans: [(Span, Days); 3],
}

struct Drawn {
    bars: Vec<(Days, Option<f64>)>,
    bright: Option<usize>,
    average: Option<f64>,
}

impl Drawn {
    fn graph(
        self,
        cx: &Context,
        ground: Ground,
        figure: String,
        caption: String,
        view: &View,
        said: impl Fn(f64) -> String,
    ) -> Graph {
        let tallest = self
            .bars
            .iter()
            .filter_map(|(_, value)| *value)
            .fold(0.0_f64, f64::max);
        #[expect(clippy::cast_possible_truncation, reason = "a share of a bar's height")]
        let share = |value: f64| (tallest > 0.0).then(|| (value / tallest) as f32);
        let labels = labels(&self.bars);
        Graph {
            ground,
            figure,
            caption,
            spoken: spoken(cx, &self.bars, said),
            bars: self
                .bars
                .iter()
                .zip(labels)
                .enumerate()
                .map(|(at, ((_, value), label))| Bar {
                    label,
                    height: value.and_then(share),
                    bright: self.bright == Some(at),
                })
                .collect(),
            average: self.average.and_then(share),
            days: view.days.clone(),
            span: view.span(),
            earlier: view.days.step(-1),
            later: view
                .days
                .step(1)
                .filter(|_| view.days.to.as_str() < cx.today.as_str()),
            spans: view.spans.clone(),
        }
    }
}

struct View {
    days: Days,
    spans: [(Span, Days); 3],
}

impl View {
    fn new(cx: &Context, days: Days, calendar_month: bool) -> Option<Self> {
        let end = days.to.as_str().min(cx.today.as_str());
        let month = if calendar_month {
            Days::months_to(end, 1)?
        } else {
            Days::ending(end, 30)?
        };
        Some(Self {
            spans: [
                (Span::Week, Days::ending(end, 7)?),
                (Span::Month, month),
                (Span::Year, Days::months_to(end, MONTH_BARS)?),
            ],
            days,
        })
    }

    fn span(&self) -> Option<Span> {
        match (self.days.whole_months(), self.days.count()) {
            (Some(MONTH_BARS), _) => Some(Span::Year),
            (Some(1), _) | (_, 30) => Some(Span::Month),
            (_, 7) => Some(Span::Week),
            _ => None,
        }
    }
}

fn single_months(bars: &[(Days, Option<f64>)]) -> bool {
    bars.first().is_some_and(|(days, _)| days.count() > 7)
}

fn labels(bars: &[(Days, Option<f64>)]) -> Vec<String> {
    let last = bars.len().saturating_sub(1);
    let dated = |day: &str| format!("{} {}", say::number_of_day(day), say::month_short(day));
    let initial = |name: &str| name.chars().take(1).collect::<String>();
    bars.iter()
        .enumerate()
        .map(|(at, (days, _))| {
            if single_months(bars) {
                initial(say::month(&days.from))
            } else if days.from != days.to {
                format!(
                    "{}–{}",
                    say::number_of_day(&days.from),
                    say::number_of_day(&days.to)
                )
            } else if bars.len() <= 7 {
                if bars.iter().any(|(bar, _)| bar.from != bar.to) {
                    say::number_of_day(&days.from).to_owned()
                } else {
                    initial(say::weekday(&days.from))
                }
            } else if at == 0 || at == last {
                dated(&days.from)
            } else if at.is_multiple_of(7) && at + 4 < bars.len() {
                say::number_of_day(&days.from).to_owned()
            } else {
                String::new()
            }
        })
        .collect()
}

fn named(cx: &Context, bars: &[(Days, Option<f64>)], days: &Days) -> String {
    if single_months(bars) {
        say::month(&days.from).to_owned()
    } else if days.from == days.to {
        say::opening(&cx.day(&days.from))
    } else {
        cx.range(days)
    }
}

fn spoken(cx: &Context, bars: &[(Days, Option<f64>)], said: impl Fn(f64) -> String) -> String {
    let measured = || {
        bars.iter()
            .filter_map(|(days, value)| value.map(|v| (days, v)))
    };
    let (Some(high), Some(low)) = (
        measured().max_by(|a, b| a.1.total_cmp(&b.1)),
        measured().min_by(|a, b| a.1.total_cmp(&b.1)),
    ) else {
        return words::reply_graph_empty().to_owned();
    };
    let template = if single_months(bars) {
        words::reply_graph_spoken_month()
    } else {
        words::reply_graph_spoken()
    };
    fill(
        template,
        &[
            ("high", &said(high.1)),
            ("high_day", &named(cx, bars, high.0)),
            ("low", &said(low.1)),
            ("low_day", &named(cx, bars, low.0)),
        ],
    )
}

pub(super) struct Measured {
    pub sentence: Vec<Piece>,
    pub graph: Graph,
    pub source: String,
    pub empty: bool,
}

pub(super) fn health_days(cx: &Context, metric: &str, asked: Option<Days>) -> Option<Days> {
    let Some(days) = asked else {
        return Days::ending(&cx.today, 7);
    };
    let this_week = days.week().is_some() && days.from <= cx.today && cx.today <= days.to;
    if this_week && metric == "sleep_min" {
        return Days::ending(&cx.today, 7);
    }
    if days.count() <= DAY_BARS {
        return Some(days);
    }
    let end = days.to.min(cx.today.clone());
    let months = i64::try_from(Days::new(days.from, end.clone()).each_month().len()).ok()?;
    Days::months_to(&end, months.min(MONTH_BARS))
}

fn owner(reads: &mut impl Reads) -> Option<String> {
    reads
        .rows(&entity::VAULT_INFO, &Args::new())
        .into_iter()
        .next()
        .map(|vault| vault.self_id)
}

pub(super) fn health(
    reads: &mut impl Reads,
    cx: &Context,
    metric: &str,
    days: &Days,
) -> Option<Measured> {
    let person = owner(reads)?;
    let args = Args::new().text("metric", metric).text("person", &person);
    let by_day = days.count() <= DAY_BARS;
    let (bars, total, counted) = if by_day {
        let rows: Vec<DayTotalRow> = reads.rows(
            &health::METRIC_TREND,
            &args.day("from_day", &days.from).day("to_day", &days.to),
        );
        let bars: Vec<(Days, Option<f64>)> = days
            .each_day()
            .into_iter()
            .map(|day| {
                let value = rows.iter().find(|row| row.day == day.from);
                (day, value.map(|row| row.value))
            })
            .collect();
        let total: f64 = rows.iter().map(|row| row.value).sum();
        (bars, total, rows.len())
    } else {
        let last = last_of_month(&days.to)?;
        let months = reads
            .rows(&health::METRIC_MONTHS, &args.day("to_day", &last))
            .into_iter()
            .next()
            .unwrap_or_default();
        let mut total = 0.0;
        let mut counted = 0_usize;
        let mut bars = Vec::new();
        for (month, (sum, held)) in days.each_month().into_iter().rev().zip(months) {
            total += sum;
            counted += usize::try_from(held).unwrap_or_default();
            let value = (held > 0).then(|| {
                if metric == "sleep_min" {
                    sum / held as f64
                } else {
                    sum
                }
            });
            bars.push((month, value));
        }
        bars.reverse();
        (bars, total, counted)
    };
    let view = View::new(cx, days.clone(), false)?;
    let source = {
        let shown = Days::new(&days.from, days.to.as_str().min(cx.today.as_str()));
        let template = match metric {
            "sleep_min" => words::reply_source_sleep(),
            "steps" => words::reply_source_steps(),
            "active_energy_kcal" => words::reply_source_energy(),
            _ => words::reply_source_exercise(),
        };
        fill(template, &[("range", &cx.range(&shown))])
    };
    let mean = (counted > 0).then(|| total / counted as f64);
    let said = |value: f64| match metric {
        "sleep_min" | "exercise_min" => say::hours(value),
        "active_energy_kcal" => fill(words::reply_kcal(), &[("n", &grouped(value))]),
        _ => grouped(value),
    };
    let (sentence, bright, figure, caption) = if metric == "sleep_min" {
        slept(cx, days, &bars, mean)
    } else {
        moved(cx, metric, days, &bars, total)
    };
    let average = mean.filter(|_| metric == "sleep_min" && days.count() > 7);
    Some(Measured {
        sentence: vec![Piece::text(sentence)],
        graph: Drawn {
            bars,
            bright,
            average,
        }
        .graph(cx, Ground::of(metric), figure, caption, &view, said),
        source,
        empty: counted == 0,
    })
}

impl Ground {
    fn of(metric: &str) -> Self {
        if metric == "sleep_min" {
            Self::Night
        } else {
            Self::Rose
        }
    }
}

type Told = (String, Option<usize>, String, String);

fn slept(cx: &Context, days: &Days, bars: &[(Days, Option<f64>)], mean: Option<f64>) -> Told {
    let when = if days.to == cx.today && days.whole_months().is_none() {
        match days.count() {
            7 => words::reply_this_week().to_owned(),
            n => fill(words::reply_last_nights(), &[("n", &n.to_string())]),
        }
    } else {
        cx.during(days)
    };
    let Some(mean) = mean else {
        return (
            fill(words::reply_slept_none(), &[("when", &when)]),
            None,
            "0 h".to_owned(),
            words::reply_caption_night().to_owned(),
        );
    };
    let last = bars.iter().enumerate().find_map(|(at, (day, value))| {
        (days.count() <= 7 && day.from == cx.today && day.from == day.to)
            .then_some(at)
            .zip(*value)
    });
    let Some((at, minutes)) = last else {
        let d = say::hours(mean);
        return (
            fill(words::reply_slept_average(), &[("d", &d), ("when", &when)]),
            None,
            d,
            words::reply_caption_night().to_owned(),
        );
    };
    let d = say::hours(minutes);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "minutes between two nights"
    )]
    let apart = (minutes.round() - mean.round()) as i64;
    let alone = bars.iter().filter(|(_, value)| value.is_some()).count() == 1;
    let sentence = if alone {
        fill(words::reply_slept_only(), &[("d", &d)])
    } else if apart == 0 {
        fill(words::reply_slept_same(), &[("d", &d), ("when", &when)])
    } else {
        let way = if apart > 0 {
            words::reply_above()
        } else {
            words::reply_below()
        };
        fill(
            words::reply_slept_last(),
            &[
                ("d", &d),
                ("n", &apart_words(apart.abs())),
                ("way", way),
                ("when", &when),
            ],
        )
    };
    (
        sentence,
        Some(at),
        d,
        words::reply_caption_last_night().to_owned(),
    )
}

fn apart_words(minutes: i64) -> String {
    if minutes < 60 {
        say::minutes_of(minutes)
    } else {
        say::hours(minutes as f64)
    }
}

fn moved(
    cx: &Context,
    metric: &str,
    days: &Days,
    bars: &[(Days, Option<f64>)],
    total: f64,
) -> Told {
    let when = cx.so_far(days);
    let (template, none, caption) = match metric {
        "steps" => (
            words::reply_steps(),
            words::reply_steps_none(),
            words::reply_caption_steps(),
        ),
        "active_energy_kcal" => (
            words::reply_energy(),
            words::reply_energy_none(),
            words::reply_caption_energy(),
        ),
        _ => (
            words::reply_exercise(),
            words::reply_exercise_none(),
            words::reply_caption_exercise(),
        ),
    };
    let said = |value: f64| {
        if metric == "exercise_min" {
            say::hours(value)
        } else {
            grouped(value)
        }
    };
    let caption_when = if days.week().is_some() && days.from < cx.today && cx.today < days.to {
        words::reply_since_monday().to_owned()
    } else {
        when.clone()
    };
    let caption = fill(caption, &[("when", &caption_when)]);
    let figure = if metric == "active_energy_kcal" {
        fill(words::reply_kcal(), &[("n", &said(total))])
    } else {
        said(total)
    };
    let mut held = bars
        .iter()
        .enumerate()
        .filter_map(|(at, (day, value))| value.map(|value| (at, day, value)));
    let Some(first) = held.next() else {
        return (
            fill(none, &[("when", &cx.during(days))]),
            None,
            figure,
            caption,
        );
    };
    let more = held.clone().next().is_some();
    let (at, day, most) = held.fold(first, |best, bar| if bar.2 > best.2 { bar } else { best });
    let mut sentence = fill(template, &[("n", &said(total)), ("when", &when)]);
    if more {
        let (template, name) = if single_months(bars) {
            (words::reply_best_month(), say::month(&day.from).to_owned())
        } else if days.count() <= 7 {
            let name = if day.from == cx.today {
                say::opening(words::said_today())
            } else {
                say::weekday(&day.from).to_owned()
            };
            (words::reply_best_day(), name)
        } else {
            (
                words::reply_best_day(),
                format!(
                    "{} {}",
                    say::number_of_day(&day.from),
                    say::month(&day.from)
                ),
            )
        };
        sentence.push(' ');
        sentence.push_str(&fill(template, &[("day", &name), ("n", &said(most))]));
    }
    (sentence, more.then_some(at), figure, caption)
}

pub(super) fn spending_days(cx: &Context, asked: Option<Days>) -> Option<Days> {
    let Some(days) = asked else {
        return Days::months_to(&cx.today, 1);
    };
    let limit = shift_day(&cx.today, 1 - 7 * 52 * 10)?;
    let days = Days::new(days.from.max(limit), days.to);
    if days.each_month().len() > WEEK_BARS {
        let end = days.to.min(cx.today.clone());
        return Days::months_to(&end, MONTH_BARS);
    }
    Some(days)
}

fn spending_bars(days: &Days) -> (Vec<Days>, &'static str) {
    if days.count() <= 12 {
        return (days.each_day(), words::reply_by_day());
    }
    let weeks = days.each_week();
    if weeks.len() <= WEEK_BARS && days.whole_months().is_none_or(|months| months == 1) {
        (weeks, words::reply_by_week())
    } else {
        (days.each_month(), words::reply_by_month())
    }
}

pub(super) struct Spent {
    pub measured: Measured,
    pub currency: String,
    pub top: Option<(String, String)>,
}

fn currency(reads: &mut impl Reads, cx: &Context) -> Option<String> {
    let from = shift_day(&cx.today, -365)?;
    reads
        .every(&money::CURRENCIES, &Args::new().text("from_day", from))
        .into_iter()
        .min_by(|a, b| {
            b.line_count
                .cmp(&a.line_count)
                .then_with(|| a.currency.cmp(&b.currency))
        })
        .map(|row| row.currency)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct About<'a> {
    pub category: Option<(&'a str, &'a str)>,
    pub title: Option<&'a str>,
}

pub(super) fn spending(
    reads: &mut impl Reads,
    cx: &Context,
    days: &Days,
    about: &About<'_>,
) -> Option<Spent> {
    let currency = currency(reads, cx)?;
    let (runs, step) = spending_bars(days);
    let title = about.title.unwrap_or_default();
    let rows = reads.every(
        &report::SPENT,
        &report::spent_args(&runs_of(&runs), &currency, title)?,
    );
    let categories = rows
        .iter()
        .filter(|row| row.category_id.is_some() && row.amounts.iter().flatten().sum::<i64>() < 0)
        .count();
    let category = about.category.map(|(id, _)| id);
    let spent = report::spending_of(rows, &runs_of(&runs), category);
    let largest = reads
        .rows(
            &report::LARGEST,
            &Args::new()
                .text("currency", &currency)
                .text("title", title.to_lowercase())
                .day("from_day", &days.from)
                .day("to_day", &days.to)
                .text("category", category.unwrap_or_default()),
        )
        .into_iter()
        .next();
    let amount = say::money(spent.total_minor, &currency);
    let what = about
        .category
        .map(|(_, name)| say::inside(name))
        .or_else(|| {
            about.title.map(|asked| {
                largest
                    .as_ref()
                    .filter(|row| row.title.to_lowercase() == asked.to_lowercase())
                    .map_or_else(|| asked.to_owned(), |row| row.title.clone())
            })
        });
    let when = cx.so_far(days);
    let said = [
        ("amount", amount.as_str()),
        ("what", what.as_deref().unwrap_or_default()),
        ("when", when.as_str()),
    ];
    let first = fill(
        match (spent.total_minor > 0, what.is_some()) {
            (true, true) => words::reply_spent_on(),
            (true, false) => words::reply_spent(),
            (false, true) => words::reply_spent_none_on(),
            (false, false) => words::reply_spent_none(),
        },
        &said,
    );
    let mut sentence = vec![Piece::text(first)];
    let mut bright = None;
    if let Some(row) = largest.as_ref().filter(|_| spent.total_minor > 0) {
        bright = runs
            .iter()
            .position(|run| run.from <= row.posted_on && row.posted_on <= run.to);
        if row.payments > 1 {
            sentence.push(Piece::next());
            sentence.extend(phrase(
                words::reply_largest(),
                &[
                    ("title", Piece::link(&row.title, "txn", &row.id)),
                    (
                        "amount",
                        Piece::text(say::money(row.amount_minor, &currency)),
                    ),
                ],
            ));
        }
    }
    let payments = largest.as_ref().map_or(0, |row| row.payments);
    let shown = Days::new(&days.from, days.to.as_str().min(cx.today.as_str()));
    let source = fill(
        if payments == 1 {
            words::reply_payments_one()
        } else {
            words::reply_payments()
        },
        &[
            ("n", &grouped(payments as f64)),
            ("range", &cx.range(&shown)),
        ],
    );
    let caption = fill(
        if what.is_some() {
            words::reply_caption_spent_on()
        } else {
            words::reply_caption_spent()
        },
        &[
            ("what", what.as_deref().unwrap_or_default()),
            ("step", step),
        ],
    );
    #[expect(clippy::cast_precision_loss, reason = "money as a bar's height")]
    let bars = runs
        .into_iter()
        .zip(&spent.bars)
        .map(|(run, minor)| {
            (
                run,
                minor.filter(|minor| *minor > 0).map(|minor| minor as f64),
            )
        })
        .collect();
    let view = View::new(cx, days.clone(), true)?;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "whole minor units, read back"
    )]
    let graph = Drawn {
        bars,
        bright,
        average: None,
    }
    .graph(cx, Ground::Navy, amount, caption, &view, |minor| {
        say::money(minor as i64, &currency)
    });
    Some(Spent {
        measured: Measured {
            sentence,
            graph,
            source,
            empty: payments == 0,
        },
        top: spent
            .top
            .filter(|_| categories > 1)
            .map(|(id, title, _)| (id, title)),
        currency,
    })
}

fn runs_of(days: &[Days]) -> Vec<report::Days> {
    days.iter()
        .map(|run| report::Days {
            from: run.from.clone(),
            to: run.to.clone(),
        })
        .collect()
}

pub(super) fn away(cx: &Context, day: &str) -> Option<i64> {
    days_between(&cx.today, day)
}
