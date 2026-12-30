use super::{
    Clock, Fact, Saved,
    schedule::{self, Times},
};
use crate::{
    glance::instant_ms,
    money::{Amount, format},
};
use centraid_vault::{
    commands::{
        money_repeat::payment_days,
        widget::{Button, Layout, Part, Size, Source, Style},
    },
    time::zone::{parse_wall_iso, wall_weekday},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Open(Source, String),
    Choose,
    Add(Option<String>),
    Tick(String, i64),
    Taken(String, i64, String, String),
    Glass(String, i64),
}

#[derive(Debug, Clone)]
pub struct Action {
    pub text: String,
    pub spoken: String,
    pub target: Target,
}

impl Action {
    fn new(text: &str, spoken: impl Into<String>, target: Target) -> Self {
        Self {
            text: text.to_owned(),
            spoken: spoken.into(),
            target,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Line {
    pub source: Source,
    pub style: Style,
    pub text: String,
    pub detail: String,
    pub unit: String,
    pub spoken: String,
    pub percent: Option<u32>,
    pub photo: Option<String>,
    pub open: Target,
    pub button: Option<Action>,
}

fn clipped(s: &str, max: usize) -> String {
    let mut text = s.chars().take(max).collect::<String>();
    if text.len() < s.len() {
        text.pop();
        text.push('…');
    }
    text
}

impl Line {
    fn new(part: &Part, id: &str, text: &str, detail: &str) -> Self {
        let text = clipped(text, if part.style == Style::Text { 220 } else { 80 });
        let detail = clipped(detail, 96);
        let spoken = if detail.is_empty() {
            text.clone()
        } else {
            format!("{text}. {detail}")
        };
        Self {
            source: part.source,
            style: part.style,
            text,
            detail,
            spoken,
            unit: String::new(),
            percent: None,
            photo: None,
            open: Target::Open(part.source, id.to_owned()),
            button: None,
        }
    }
    fn missing(part: &Part) -> Self {
        let mut line = Self::new(part, "", "This item was deleted.", "Choose another");
        line.style = Style::Row;
        line.open = Target::Choose;
        line
    }
}

#[derive(Clone, Debug)]
pub struct Widget {
    pub title: String,
    pub subtitle: String,
    pub size: Size,
    pub lines: Vec<Line>,
    pub button: Option<Action>,
    pub open: Target,
    pub more: String,
    pub spoken: String,
    pub refresh: Vec<i64>,
    pub version: i64,
}

impl Widget {
    pub(super) fn missing(saved: &Saved) -> Self {
        Self {
            title: "This widget was deleted.".into(),
            subtitle: "Choose another".into(),
            size: saved.recipe.size,
            lines: Vec::new(),
            button: None,
            open: Target::Choose,
            more: String::new(),
            spoken: "This widget was deleted. Choose another.".into(),
            refresh: Vec::new(),
            version: 0,
        }
    }
}

fn short_date(day: &str) -> Option<String> {
    let wall = parse_wall_iso(day)?;
    let weekday = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"]
        .get(usize::try_from(wall_weekday(wall)).ok()?)?;
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    .get(usize::try_from(wall.month - 1).ok()?)?;
    Some(format!("{weekday} {} {month}", wall.day))
}

fn money(minor: i64, currency: &str) -> String {
    format(
        &Amount::new(
            minor,
            currency,
            u32::from(centraid_ontology::money::minor_units(currency)),
        ),
        "en",
    )
}

fn number(count: i64, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

fn safe_name(name: &str, fallback: &str, visible: bool) -> String {
    if !visible && name.chars().any(char::is_numeric) {
        fallback.to_owned()
    } else {
        name.to_owned()
    }
}

#[must_use]
pub fn display_title(saved: &Saved) -> String {
    safe_name(
        &saved.title,
        "Widget",
        saved.recipe.show_amounts
            || !saved
                .recipe
                .parts
                .iter()
                .any(|p| matches!(p.source, Source::Goal | Source::Payments)),
    )
}

fn capacity(saved: &Saved) -> usize {
    match saved.recipe.size {
        Size::Small => 2,
        Size::Medium => 3,
        Size::Large if saved.recipe.layout == Layout::Single => 6,
        Size::Large => 5,
    }
}

struct Drawing<'a> {
    facts: &'a [Fact],
    times: Times<'a>,
    saved: &'a Saved,
    view: Widget,
    rows: Vec<Line>,
    extra: usize,
}

impl Drawing<'_> {
    fn reminders(&mut self, part: &Part, name: &str) {
        let mut tasks = self
            .facts
            .iter()
            .filter_map(|f| match f {
                Fact::Task(source, id, title, rev, due) if *source == part.source => {
                    Some((id, title, *rev, due))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        let total = self
            .facts
            .iter()
            .find_map(|f| match f {
                Fact::Total(source, count) if *source == part.source => Some(*count),
                _ => None,
            })
            .unwrap_or_default();
        let list = part.item_id.as_deref().unwrap_or_default();
        let add = (part.button == Some(Button::Add)).then(|| {
            Action::new(
                "Add",
                if list.is_empty() {
                    "Add a reminder".into()
                } else {
                    format!("Add to {}", clipped(name, 80))
                },
                Target::Add(part.item_id.clone()),
            )
        });
        if self.saved.recipe.layout == Layout::Single {
            self.view.button = add.clone();
            self.view.subtitle = format!("{total} to do");
        }
        if part.style == Style::Number {
            let mut line = Line::new(part, list, &total.to_string(), "To do");
            if self.saved.recipe.layout != Layout::Single {
                line.button = add;
            }
            self.rows.push(line);
            return;
        }
        if part.style == Style::Row {
            if let Some((id, title, rev, _)) = tasks.first() {
                let label = if part.source == Source::Reminders {
                    format!("{} today", number(total, "reminder"))
                } else {
                    format!("{name} · {total} to do")
                };
                let mut line = Line::new(part, list, &label, &format!("First, {title}"));
                if part.button == Some(Button::Tick) {
                    line.button = Some(Action::new(
                        "Done",
                        format!("Complete {}", clipped(title, 80)),
                        Target::Tick((*id).clone(), *rev),
                    ));
                } else if self.saved.recipe.layout != Layout::Single {
                    line.button = add;
                }
                self.rows.push(line);
            } else if self.saved.recipe.layout != Layout::Single
                && let Some(button) = add
            {
                let mut line = Line::new(part, list, name, "No reminders");
                line.button = Some(button);
                self.rows.push(line);
            }
            return;
        }
        if self.saved.recipe.layout != Layout::Single
            && !tasks.is_empty()
            && self.rows.len() < capacity(self.saved)
            && self.view.button.is_none()
        {
            self.view.button = add;
        }
        self.extra += usize::try_from(total)
            .unwrap_or_default()
            .saturating_sub(tasks.len());
        for (id, title, rev, due) in tasks.drain(..) {
            let detail = due
                .as_deref()
                .and_then(|d| self.times.due(d))
                .unwrap_or_default();
            let mut line = Line::new(part, list, title, &detail);
            line.open = Target::Open(Source::Reminders, id.clone());
            line.button = Some(Action::new(
                "Done",
                format!("Complete {}", clipped(title, 80)),
                Target::Tick(id.clone(), rev),
            ));
            self.rows.push(line);
        }
    }

    fn named(&mut self, part: &Part, id: &str) {
        let Some(Fact::Item {
            title,
            heading,
            text,
            birthday,
            currency,
            target,
            saved,
            photo,
            ..
        }) = self.facts.iter().find(|f| {
            matches!(
                f,
                Fact::Item { id: item, kind, .. }
                    if item == id && part.source.kind().is_some_and(|k| k.as_str() == kind)
            )
        })
        else {
            self.rows.push(Line::missing(part));
            return;
        };
        let line = match part.source {
            Source::List | Source::Filter => {
                self.reminders(part, title);
                return;
            }
            Source::Note => {
                let lines = centraid_vault::rich_text::parse(text.as_deref().unwrap_or_default());
                let limit = match self.saved.recipe.size {
                    Size::Small => 4,
                    Size::Medium => 5,
                    Size::Large => 8,
                };
                let body = lines
                    .iter()
                    .take(limit)
                    .map(centraid_vault::rich_text::Line::words)
                    .collect::<Vec<_>>()
                    .join("\n");
                let label = if title.is_empty() {
                    heading.as_deref().unwrap_or("Note")
                } else {
                    title
                };
                Line::new(part, id, &body, label)
            }
            Source::Person => {
                if let Some((days, day, age)) =
                    birthday.as_deref().and_then(|d| self.times.birthday(d))
                {
                    let label = if days < 2 {
                        self.times.when(&day)
                    } else {
                        number(days, "day")
                    };
                    let day = short_date(&day).unwrap_or(day);
                    let detail = age.map_or_else(
                        || format!("Birthday · {day}"),
                        |years| format!("Turns {years} on {day}"),
                    );
                    let mut line = Line::new(part, id, &format!("{title} · {label}"), &detail);
                    if self.saved.recipe.layout == Layout::Single {
                        if days < 2 {
                            line.text = label;
                        } else {
                            line.text = days.to_string();
                            line.unit = "days".into();
                        }
                    }
                    line
                } else {
                    Line::new(part, id, title, "Add a birthday")
                }
            }
            Source::Album => {
                let mut line = Line::new(
                    part,
                    id,
                    title,
                    if photo.is_some() { "" } else { "No photos yet" },
                );
                line.photo = photo.clone();
                line
            }
            Source::Goal => {
                let shown = self.saved.recipe.show_amounts;
                let name = safe_name(title, "Savings goal", shown);
                if let (true, Some(currency), Some(saved), Some(target)) =
                    (shown, currency, saved, target)
                    && *target > 0
                {
                    let pct = u32::try_from(
                        (i128::from(*saved) * 100 / i128::from(*target)).clamp(0, 100),
                    )
                    .unwrap_or_default();
                    let detail = format!(
                        "{} of {}",
                        money(*saved, currency),
                        money(*target, currency)
                    );
                    let mut line = Line::new(part, id, &name, &detail);
                    if self.saved.recipe.layout == Layout::Single {
                        line.text = money(*saved, currency);
                        line.detail = format!("of {}", money(*target, currency));
                    }
                    line.percent = Some(pct);
                    line.spoken = format!("{}. {pct} percent saved.", line.spoken);
                    line
                } else {
                    Line::new(part, id, &name, "Amounts hidden")
                }
            }
            _ => return,
        };
        self.rows.push(line);
    }

    fn events(&mut self, part: &Part) {
        let layout = self.saved.recipe.layout;
        let mut entries = schedule::events(&mut self.times, self.facts, layout).unwrap_or_default();
        if layout == Layout::Evening {
            let mut kept = false;
            entries.retain(|e| {
                let take = !e.tomorrow || !kept;
                kept |= e.tomorrow;
                take
            });
        }
        if matches!(layout, Layout::Morning | Layout::Mix) {
            self.extra += entries.len().saturating_sub(2);
            if let Some(first) = entries.first() {
                let mut detail = first.when.clone();
                if let Some(second) = entries.get(1) {
                    detail.push_str(&format!(", then {} at {}", second.title, second.when));
                }
                self.rows
                    .push(Line::new(part, &first.id, &first.title, &detail));
            }
        } else {
            for entry in entries {
                self.rows
                    .push(Line::new(part, &entry.id, &entry.title, &entry.when));
            }
        }
    }

    fn water(&mut self, part: &Part) {
        for f in self.facts {
            if let Fact::Water(ml, count) = f {
                let litres = ml / 1000.0;
                let unit = if (*ml - 1000.0).abs() < f64::EPSILON {
                    "litre"
                } else {
                    "litres"
                };
                let mut row = Line::new(part, "", &format!("{litres} {unit}"), "Water today");
                if part.style == Style::Number && self.saved.recipe.layout == Layout::Single {
                    row.text = litres.to_string();
                    row.unit = unit.into();
                    row.detail.clear();
                }
                if part.button == Some(Button::Glass) {
                    row.button = Some(Action::new(
                        "Glass",
                        "Add a glass of water",
                        Target::Glass(self.times.day.clone(), *count),
                    ));
                }
                self.rows.push(row);
            }
        }
    }

    fn medicines(&mut self, part: &Part) {
        let mut open = Vec::new();
        for fact in self.facts {
            let Fact::Medicine(id, name, rev, plan, recorded) = fact else {
                continue;
            };
            if !plan.on(&self.times.day) {
                continue;
            }
            for slot in &plan.times {
                if recorded.split(',').any(|value| value == slot) {
                    continue;
                }
                let at = format!("{}T{slot}", self.times.day);
                if let Ok(ms) = instant_ms(&at, self.times.clock.zone) {
                    self.times.change(ms);
                    open.push((ms, name, id, slot, *rev));
                }
            }
        }
        open.sort_unstable();
        if let Some((ms, name, id, slot, rev)) = open.first().copied() {
            let when = self.times.time(ms);
            let label = if ms <= self.times.clock.now {
                "Due"
            } else {
                "At"
            };
            let due = open
                .iter()
                .take_while(|next| next.0 <= self.times.clock.now)
                .count();
            let detail = if due > 1 {
                format!("{label} {when} · {} more due", due - 1)
            } else {
                format!("{label} {when}")
            };
            let mut line = Line::new(part, id, name, &detail);
            if part.button == Some(Button::Taken) && ms <= self.times.clock.now {
                line.button = Some(Action::new(
                    "Taken",
                    format!("Mark {} at {when} taken", clipped(name, 80)),
                    Target::Taken(id.clone(), rev, self.times.day.clone(), slot.clone()),
                ));
            }
            self.rows.push(line);
        }
    }

    fn birthdays(&mut self, part: &Part) {
        let days = if self.saved.recipe.layout == Layout::Week {
            7
        } else {
            2
        };
        let mut people = self
            .facts
            .iter()
            .filter_map(|f| {
                let Fact::Birthday(id, title, date) = f else {
                    return None;
                };
                let (n, day, age) = self.times.birthday(date)?;
                (n < days).then_some((day, title, id, age))
            })
            .collect::<Vec<_>>();
        people.sort_unstable();
        if self.saved.recipe.layout == Layout::Morning {
            self.extra += people.len().saturating_sub(1);
        }
        for (day, title, id, age) in people {
            let text = age.map_or_else(
                || format!("{title}’s birthday"),
                |n| format!("{title} turns {n}"),
            );
            self.rows
                .push(Line::new(part, id, &text, &self.times.when(&day)));
            if self.saved.recipe.layout == Layout::Morning {
                break;
            }
        }
    }

    fn payments(&mut self, part: &Part) {
        let mut bills = Vec::new();
        for fact in self.facts {
            let Fact::Payment {
                id,
                title,
                start,
                rule,
                effective,
                amount,
                currency,
                decided,
                stopped,
                next,
            } = fact
            else {
                continue;
            };
            for day in payment_days(
                rule,
                start,
                effective.max(&self.times.day),
                &self.times.tomorrow,
                2,
            ) {
                if stopped.as_ref().is_some_and(|end| end <= &day)
                    || next.as_ref().is_some_and(|end| end <= &day)
                    || decided.split(',').any(|d| d == day)
                {
                    continue;
                }
                let detail = amount
                    .zip(currency.as_ref())
                    .map_or_else(String::new, |(v, c)| money(v.saturating_abs(), c));
                let title = safe_name(
                    title.as_deref().unwrap_or("Payment"),
                    "Payment",
                    self.saved.recipe.show_amounts,
                );
                bills.push((day, title, id, detail));
            }
        }
        bills.sort_unstable();
        if self.saved.recipe.layout == Layout::Morning {
            self.extra += bills.len().saturating_sub(1);
        }
        for (day, title, id, detail) in bills {
            let text = format!("{title} due {}", self.times.when(&day).to_lowercase());
            self.rows.push(Line::new(part, id, &text, &detail));
            if self.saved.recipe.layout == Layout::Morning {
                break;
            }
        }
    }

    fn part(&mut self, part: &Part) {
        if let Some(id) = part.item_id.as_deref() {
            self.named(part, id);
            return;
        }
        match part.source {
            Source::Water => self.water(part),
            Source::Medicines => self.medicines(part),
            Source::Events => self.events(part),
            Source::Birthdays => self.birthdays(part),
            Source::Payments => self.payments(part),
            Source::Reminders => self.reminders(part, "Reminders"),
            _ => {}
        }
    }
}

pub(super) fn draw(facts: &[Fact], clock: &Clock<'_>, saved: &Saved) -> Widget {
    let Some(Fact::State(id, rev, writes, recipe)) = facts.first() else {
        return Widget::missing(saved);
    };
    if !saved.id.is_empty()
        && (id.as_ref() != Some(&saved.id)
            || *rev != saved.rev
            || recipe.as_ref() != Some(&saved.recipe))
    {
        return Widget::missing(saved);
    }
    let Some(times) = Times::new(clock) else {
        return Widget::missing(saved);
    };
    let mut view = Widget::missing(saved);
    let recipe = &saved.recipe;
    view.title = display_title(saved);
    view.subtitle = String::new();
    view.version = *writes;
    view.open = if recipe.layout == Layout::Single {
        let p = &recipe.parts[0];
        Target::Open(p.source, p.item_id.clone().unwrap_or_default())
    } else {
        Target::Choose
    };
    if recipe.layout == Layout::Morning {
        let wall = clock.zone.zoned_parts(clock.now);
        let index = usize::try_from(wall_weekday(wall)).unwrap_or_default();
        let weekday = [
            "Sunday",
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
        ][index];
        view.subtitle = std::mem::replace(&mut view.title, format!("{weekday} {}", wall.day));
    }
    let mut drawing = Drawing {
        facts,
        times,
        saved,
        view,
        rows: Vec::new(),
        extra: 0,
    };
    for part in recipe.parts.iter().filter(|p| !p.off) {
        drawing.part(part);
    }
    let Drawing {
        times,
        mut view,
        mut rows,
        extra,
        ..
    } = drawing;
    if recipe.layout == Layout::Single && rows.first().is_some_and(|r| r.open == Target::Choose) {
        view.title = "Item unavailable".into();
        view.open = Target::Choose;
    }
    if recipe.layout != Layout::Single {
        view.open = rows
            .first()
            .map_or(Target::Choose, |line| line.open.clone());
    } else if matches!(recipe.parts[0].source, Source::Payments | Source::Birthdays)
        && let Some(first) = rows.first()
    {
        view.open = first.open.clone();
    }
    let capacity = capacity(saved);
    let remaining = extra + rows.len().saturating_sub(capacity);
    if remaining > 0 {
        view.more = format!("{remaining} more");
    }
    rows.truncate(capacity);
    if rows.is_empty() && view.subtitle.is_empty() {
        view.subtitle = "Nothing due".to_owned();
    }
    view.lines = rows;
    view.refresh = times.changes.into_iter().collect();
    view.spoken = [&view.title, &view.subtitle]
        .into_iter()
        .chain(view.lines.iter().map(|l| &l.spoken))
        .chain([&view.more])
        .filter(|s| !s.is_empty())
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(". ");
    view
}
