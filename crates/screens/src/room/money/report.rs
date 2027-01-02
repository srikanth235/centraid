use centraid_domain::apps::money::report::{
    CATEGORY, Category, CategoryReport, Month, OVERVIEW, Overview, Summary, Window,
};
use centraid_vault::commands::csv;

use super::super::blocks;
use super::super::door::Refused;
use super::super::export;
use super::super::frame::{Frame, room};
use super::super::screen::{Build, Event, Input, Outcome, RoomScreen};
use super::super::selector::Handler;
use super::entry::about_minor;
use super::*;
use crate::kit::civil;

pub(super) const REPORT: &str = "money/report";
const NONE: &str = "none";
const ALL: &str = "all";
const PERIODS: [usize; 4] = [1, 3, 6, 12];
const NAMED: usize = 8;

pub(super) fn resolve(key: &str) -> Option<Box<dyn RoomScreen>> {
    if key == REPORT {
        return Some(Box::<ReportRoom>::default());
    }
    let rest = key.strip_prefix("money/report/")?;
    let parts: Vec<&str> = rest.split('/').collect();
    Some(match *parts {
        [category, currency, "all", from, to, ref title @ ..] => Box::new(PaymentsRoom {
            category: category.to_owned(),
            currency: currency.to_owned(),
            from: from.to_owned(),
            to: to.to_owned(),
            title: title.join("/"),
            loaded: 0,
        }),
        [category, currency, months] => Box::new(CategoryRoom {
            key: key.to_owned(),
            category: category.to_owned(),
            view: View {
                months: months.parse().ok().filter(|n| PERIODS.contains(n))?,
                currency: currency.to_owned(),
                month: String::new(),
            },
            shown: None,
            title: String::new(),
        }),
        _ => return None,
    })
}

/// The payments behind a sum: one category or every one, between two days, or only those whose name
/// holds `title`.
pub(in super::super) fn payments(
    category: Option<&str>,
    currency: &str,
    from: &str,
    to: &str,
    title: Option<&str>,
) -> String {
    let page = format!(
        "{REPORT}/{}/{currency}/all/{from}/{to}",
        category.unwrap_or(ALL)
    );
    match title {
        Some(title) => format!("{page}/{title}"),
        None => page,
    }
}

/// What a report is looking at: how many months, in which money, and the month being read.
struct View {
    months: usize,
    currency: String,
    month: String,
}

impl Default for View {
    fn default() -> Self {
        Self {
            months: 6,
            currency: String::new(),
            month: String::new(),
        }
    }
}

fn unreadable<E>(_: E) -> Refused {
    Refused(shared::read_failed(EN))
}

fn money(minor: Option<i64>, currency: &str) -> String {
    minor.map_or_else(|| words::ahead_none(EN), |minor| fmt_minor(minor, currency))
}

fn plain(minor: i64, currency: &str) -> String {
    fmt_money::amount_text(minor, u32::from(fmt_money::minor_units(currency)))
}

fn before(months: usize) -> String {
    match months {
        1 => words::report_before_month(EN),
        12 => words::report_before_year(EN),
        months => fill(
            &words::report_before_months(EN),
            &[("n", &months.to_string())],
        ),
    }
}

fn percent(bp: i64) -> i64 {
    (bp.abs() + 50) / 100
}

fn change_words(summary: &Summary, months: usize) -> String {
    let before = before(months);
    let Some(bp) = summary.change_bp else {
        return fill(&words::report_none_before(EN), &[("before", &before)]);
    };
    let percent = percent(bp);
    let said = match bp {
        _ if percent == 0 => words::report_same(EN),
        ..=0 => words::report_less(EN),
        _ => words::report_more(EN),
    };
    fill(
        &said,
        &[("percent", &percent.to_string()), ("before", &before)],
    )
}

fn category_change(category: &Category, currency: &str) -> String {
    let Some(change) = category.change_minor else {
        return words::report_new(EN);
    };
    if change.unsigned_abs() * 100 < category.total_minor.unsigned_abs() {
        return words::report_about_same(EN);
    }
    let said = if change < 0 {
        words::report_less_by(EN)
    } else {
        words::report_more_by(EN)
    };
    fill(
        &said,
        &[("amount", &fmt_minor(change.saturating_abs(), currency))],
    )
}

fn category_title(category: &Category) -> String {
    category
        .title
        .clone()
        .unwrap_or_else(|| words::no_category_chip(EN))
}

impl View {
    fn window(&self, b: &Build<'_>) -> Result<Window, Refused> {
        Window::new(&b.door.today(), self.months, &self.currency).map_err(unreadable)
    }

    fn reading<'a>(&self, months: &'a [Month]) -> Option<&'a Month> {
        months
            .iter()
            .find(|month| month.month == self.month)
            .or_else(|| months.last())
    }

    fn period(&self, b: &mut Build<'_>) -> wire::RoomBlock {
        let options = PERIODS
            .into_iter()
            .map(|months| {
                let label = match months {
                    1 => words::report_month(EN),
                    12 => words::report_year(EN),
                    months => fill(&words::report_months(EN), &[("n", &months.to_string())]),
                };
                blocks::option(&months.to_string(), &label, months == self.months)
            })
            .collect();
        let mut choice = blocks::choice(
            &mut b.sel,
            "report/period",
            &words::report_period(EN),
            wire::RoomChoiceStyle::Segmented,
            false,
            options,
            "period",
        );
        choice.label_hidden = true;
        blocks::choice_block(choice)
    }

    fn chart(&self, b: &mut Build<'_>, summary: &Summary) -> wire::RoomBlock {
        let short = |month: &Month| {
            civil::month_short(
                EN,
                month
                    .month
                    .get(5..7)
                    .and_then(|digits| digits.parse().ok())
                    .unwrap_or_default(),
            )
        };
        let points = summary
            .months
            .iter()
            .zip(0_i32..)
            .filter_map(|(month, at)| {
                let minor = month.total_minor?;
                let shown = fmt_minor(minor, &summary.currency);
                let named = civil::month_year(EN, &month.month);
                let said = if month.unfinished {
                    fill(&words::report_so_far(EN), &[("month", &named)])
                } else {
                    named
                };
                Some(wire::RoomChartPoint {
                    id: month.month.clone(),
                    x: f64::from(at),
                    y: minor as f64,
                    x_label: short(month),
                    a11y_label: format!("{said}: {shown}"),
                    y_label: shown,
                    running: month.unfinished,
                    ..wire::RoomChartPoint::default()
                })
            })
            .collect();
        let selector_id = blocks::canvas(&mut b.sel, "chart/report", "chart");
        blocks::chart(wire::RoomChart {
            selector_id,
            summary: words::report_chart(EN, self.months as u64),
            series: vec![wire::RoomChartSeries {
                id: "spent".to_owned(),
                label: words::report_title(EN),
                hue_key: "money".to_owned(),
                mark: wire::RoomChartMark::Bar as i32,
                points,
                ..wire::RoomChartSeries::default()
            }],
            x_ticks: summary
                .months
                .iter()
                .zip(0_i32..)
                .filter(|(_, at)| self.months < 12 || at % 2 == 1)
                .map(|(month, at)| wire::RoomChartTick {
                    at: f64::from(at),
                    label: short(month),
                })
                .collect(),
            readout_point_id: self.month.clone(),
            empty_sentence: words::report_empty(EN),
            compact: true,
            ..wire::RoomChart::default()
        })
    }

    fn top(&self, b: &mut Build<'_>, summary: &Summary, caption: &str) -> wire::RoomBlock {
        let mut card = vec![blocks::figure_block(wire::RoomFigure {
            value: money(summary.total_minor, &summary.currency),
            caption: caption.to_owned(),
            ..wire::RoomFigure::default()
        })];
        if self.months > 1 {
            card.push(self.chart(b, summary));
            if let Some(month) = self.reading(&summary.months) {
                let named = civil::month_of(EN, &month.month);
                let named = if month.unfinished {
                    fill(&words::report_so_far(EN), &[("month", &named)])
                } else {
                    named
                };
                let shown = money(month.total_minor, &summary.currency);
                card.push(small_note(&format!("{named} · {shown}")));
            }
        }
        blocks::section(&mut b.sel, "section/report", "")
            .style(wire::RoomSectionStyle::Card)
            .blocks(card)
            .into_block()
    }

    fn on(&mut self, tag: &str, input: &Input) -> bool {
        match (tag, input) {
            ("period", Input::Option(picked)) => {
                if let Some(months) = picked.parse().ok().filter(|n| PERIODS.contains(n)) {
                    self.months = months;
                    self.month.clear();
                }
            }
            ("currency", Input::Option(picked)) => {
                self.currency.clone_from(picked);
                self.month.clear();
            }
            ("chart", Input::Canvas(wire::room_canvas_event::Kind::ChartScrub(scrub))) => {
                self.month.clone_from(&scrub.point_id);
            }
            _ => return false,
        }
        true
    }
}

fn span(summary: &Summary, today: &str) -> String {
    civil::days(EN, &summary.from_day, &summary.to_day, today)
}

#[derive(Default)]
struct ReportRoom {
    view: View,
    shown: Option<Overview>,
}

impl ReportRoom {
    fn content(&mut self, b: &mut Build<'_>) -> Result<(String, Vec<wire::RoomBlock>), Refused> {
        let order = currencies(b)?;
        if !order.contains(&self.view.currency) {
            self.view.currency = order.first().cloned().unwrap_or_default();
        }
        let window = self.view.window(b)?;
        let rows = read_all_pages(b, &OVERVIEW, window.args())?;
        let found = window.overview(rows).map_err(unreadable)?;
        let today = b.door.today();
        let mut content = vec![self.view.period(b)];
        if order.len() > 1 {
            let options = order
                .iter()
                .map(|code| {
                    blocks::option(code, &currency_label(code), *code == self.view.currency)
                })
                .collect();
            let choice = blocks::choice(
                &mut b.sel,
                "report/currency",
                &words::field_currency(EN),
                wire::RoomChoiceStyle::Link,
                false,
                options,
                "currency",
            );
            content.push(blocks::choice_block(choice));
        }
        let summary = &found.summary;
        if summary.total_minor.is_none() {
            content.push(blocks::empty(
                glyph("BarChart2", "app.money"),
                &words::report_empty(EN),
                None,
            ));
        } else {
            let said = change_words(summary, self.view.months);
            content.push(self.view.top(b, summary, &said));
            let rows: Vec<wire::RoomBlock> = found
                .categories
                .iter()
                .map(|category| self.line(b, category))
                .collect();
            content.push(
                blocks::section(&mut b.sel, "section/categories", &words::report_by(EN))
                    .blocks(rows)
                    .into_block(),
            );
        }
        let note = if order.len() > 1 {
            words::report_note_currencies(EN)
        } else {
            words::report_note(EN)
        };
        content.push(blocks::footnote(&note));
        let span = span(summary, &today);
        self.shown = Some(found);
        Ok((span, content))
    }

    fn line(&self, b: &mut Build<'_>, category: &Category) -> wire::RoomBlock {
        let currency = &self.view.currency;
        let id = category.category_id.as_deref().unwrap_or(NONE);
        let meta = if category.category_id.is_none() {
            let count = u64::try_from(category.payment_count).unwrap_or_default();
            words::report_to_file(EN, count)
        } else {
            category_change(category, currency)
        };
        let mut row = blocks::row(
            &mut b.sel,
            &format!("category/{id}"),
            &category_title(category),
            Handler::Open(format!("money/report/{id}/{currency}/{}", self.view.months)),
        )
        .meta(&meta)
        .amount(
            &fmt_minor(category.total_minor, currency),
            wire::RoomTone::Neutral,
        );
        if let Some(share) = category.share_bp {
            row = row.plan(&format!("{}%", percent(i64::from(share))), share);
        }
        row.into_block()
    }

    fn table(&self, span: &str) -> Option<(String, String)> {
        let found = self.shown.as_ref()?;
        let summary = &found.summary;
        let currency = &summary.currency;
        let title = words::report_title(EN);
        let mut out = table_top(
            &title,
            summary,
            span,
            &change_words(summary, self.view.months),
        )?;
        out += "\r\n";
        out += &csv::text_row(&[
            &words::field_category(EN),
            &words::report_spent(EN),
            &words::report_share_column(EN),
            &words::report_change_column(EN),
        ]);
        for category in &found.categories {
            let share = category
                .share_bp
                .map(|share| format!("{}%", percent(i64::from(share))))
                .unwrap_or_default();
            let change = category
                .change_minor
                .map(|minor| plain(minor, currency))
                .unwrap_or_default();
            out += &csv::row(&[
                csv::words(&category_title(category)),
                csv::number(&plain(category.total_minor, currency)),
                csv::number(&share),
                csv::number(&change),
            ]);
        }
        Some((format!("{title} {span}.csv"), out))
    }

    fn share(&self, e: &mut Event<'_>) -> Outcome {
        let today = e.door.today();
        let table = self
            .shown
            .as_ref()
            .and_then(|found| self.table(&span(&found.summary, &today)));
        send(e, table, &words::report_title(EN))
    }
}

fn table_top(title: &str, summary: &Summary, span: &str, said: &str) -> Option<String> {
    let currency = &summary.currency;
    let total = plain(summary.total_minor?, currency);
    let mut out = csv::text_row(&[title, span, currency]);
    out += &csv::row(&[
        csv::words(&words::report_total(EN)),
        csv::number(&total),
        csv::words(said),
    ]);
    if summary.months.len() > 1 {
        out += "\r\n";
        out += &csv::text_row(&[&words::report_month(EN), &words::report_spent(EN)]);
        for month in &summary.months {
            let named = civil::month_year(EN, &month.month);
            let named = if month.unfinished {
                fill(&words::report_so_far(EN), &[("month", &named)])
            } else {
                named
            };
            let spent = plain(month.total_minor.unwrap_or_default(), currency);
            out += &csv::row(&[csv::words(&named), csv::number(&spent)]);
        }
    }
    Some(out)
}

fn send(e: &mut Event<'_>, table: Option<(String, String)>, title: &str) -> Outcome {
    let Some((name, table)) = table else {
        return Outcome::refuse(&words::report_empty(EN));
    };
    let Ok(path) = e.door.stage_export(table.as_bytes()) else {
        return Outcome::refuse(&shared::export_prepare_failed(EN));
    };
    export::share_items(
        vec![wire::ShellShareItem {
            name,
            media_type: "text/csv".to_owned(),
            path: path.clone(),
            ..wire::ShellShareItem::default()
        }],
        title,
        "",
        &[&path],
        false,
    )
}

fn share_key(page: Frame, b: &mut Build<'_>) -> Frame {
    page.key(
        &mut b.sel,
        "key/share",
        wire::RoomKeyRole::Tool,
        "Share",
        &words::report_share(EN),
        Handler::Tag("share".to_owned()),
    )
}

impl RoomScreen for ReportRoom {
    fn key(&self) -> String {
        REPORT.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        self.shown = None;
        let content = self.content(b);
        let page = room(wire::RoomKind::PushedPage, REPORT)
            .title(&words::report_title(EN))
            .back(&mut b.sel, &words::spending_title(EN));
        match content {
            Ok((span, content)) => {
                let mut page = page.subtitle(&span);
                if self
                    .shown
                    .as_ref()
                    .is_some_and(|found| found.summary.total_minor.is_some())
                {
                    page = share_key(page, b);
                }
                page.ready(content)
            }
            Err(refused) => page.failed(&mut b.sel, &refused.0, &shared::kit_retry(EN)),
        }
        .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if tag == "share" {
            return self.share(e);
        }
        self.view.on(tag, input);
        Outcome::default()
    }
}

struct CategoryRoom {
    key: String,
    category: String,
    view: View,
    shown: Option<CategoryReport>,
    title: String,
}

fn title_of(b: &mut Build<'_>, category: &str) -> Result<String, Refused> {
    if category == NONE {
        return Ok(words::no_category_chip(EN));
    }
    let found = b.run(&reads::CATEGORY_BY_ID, &Args::new().text("id", category))?;
    Ok(found
        .rows
        .into_iter()
        .next()
        .map_or_else(|| words::no_category_chip(EN), |held| held.title))
}

impl CategoryRoom {
    fn table(&self, span: &str) -> Option<(String, String)> {
        let found = self.shown.as_ref()?;
        let currency = &found.summary.currency;
        let said = self.said(&found.summary);
        let mut out = table_top(&self.title, &found.summary, span, &said)?;
        out += "\r\n";
        out += &csv::text_row(&[
            &words::report_where(EN),
            &words::report_spent(EN),
            &words::report_payments(EN),
        ]);
        for payee in found.payees.iter().take(NAMED) {
            out += &csv::row(&[
                csv::words(&payee.title),
                csv::number(&plain(payee.total_minor, currency)),
                csv::number(&payee.payment_count.to_string()),
            ]);
        }
        out += "\r\n";
        out += &csv::text_row(&[
            &words::report_largest(EN),
            &words::report_spent(EN),
            &words::field_date(EN),
        ]);
        for payment in &found.largest {
            out += &csv::row(&[
                csv::words(&payment.payee),
                csv::number(&plain(payment.amount_minor, currency)),
                csv::words(&payment.posted_on),
            ]);
        }
        Some((format!("{} {span}.csv", self.title), out))
    }

    fn said(&self, summary: &Summary) -> String {
        summary.full_month_average_minor.map_or_else(
            || change_words(summary, self.view.months),
            |minor| {
                fill(
                    &words::report_full_month(EN),
                    &[("amount", &about_minor(minor, &self.view.currency))],
                )
            },
        )
    }

    fn content(&mut self, b: &mut Build<'_>) -> Result<(String, Vec<wire::RoomBlock>), Refused> {
        let window = self.view.window(b)?;
        let category = Some(self.category.as_str()).filter(|id| *id != NONE);
        let rows = read_all_pages(b, &CATEGORY, window.category_args(category))?;
        let found = window.category(rows).map_err(unreadable)?;
        let today = b.door.today();
        let summary = &found.summary;
        let mut content = vec![self.view.period(b)];
        if summary.total_minor.is_none() {
            content.push(blocks::empty(
                glyph("BarChart2", "app.money"),
                &words::report_empty(EN),
                None,
            ));
            return Ok((span(summary, &today), content));
        }
        content.push(self.view.top(b, summary, &self.said(summary)));
        content.extend(self.places(b, &found));
        content.extend(self.largest(b, &found, &today));
        let span = span(summary, &today);
        self.shown = Some(found);
        Ok((span, content))
    }

    fn places(&self, b: &mut Build<'_>, found: &CategoryReport) -> Option<wire::RoomBlock> {
        let currency = &self.view.currency;
        let rows: Vec<wire::RoomBlock> = found
            .payees
            .iter()
            .take(NAMED)
            .enumerate()
            .map(|(at, payee)| {
                let count = u64::try_from(payee.payment_count).unwrap_or_default();
                blocks::still_row(&mut b.sel, &format!("payee/{at}"), &payee.title)
                    .meta(&words::report_times(EN, count))
                    .amount(
                        &fmt_minor(payee.total_minor, currency),
                        wire::RoomTone::Neutral,
                    )
                    .into_block()
            })
            .collect();
        (!rows.is_empty()).then(|| {
            blocks::section(&mut b.sel, "section/payees", &words::report_where(EN))
                .blocks(rows)
                .into_block()
        })
    }

    fn largest(
        &self,
        b: &mut Build<'_>,
        found: &CategoryReport,
        today: &str,
    ) -> Option<wire::RoomBlock> {
        let currency = &self.view.currency;
        let mut rows: Vec<wire::RoomBlock> = found
            .largest
            .iter()
            .map(|payment| {
                blocks::row(
                    &mut b.sel,
                    &format!("payment/{}", payment.id),
                    &payment.payee,
                    Handler::Open(format!("money/txn/{}", payment.id)),
                )
                .meta(&civil::short(EN, &payment.posted_on, today))
                .amount(
                    &fmt_minor(payment.amount_minor, currency),
                    wire::RoomTone::Neutral,
                )
                .into_block()
            })
            .collect();
        if rows.is_empty() {
            return None;
        }
        let shown = i64::try_from(rows.len()).unwrap_or_default();
        if found.payment_count > shown {
            let count = u64::try_from(found.payment_count).unwrap_or_default();
            rows.push(
                blocks::row(
                    &mut b.sel,
                    "payments/all",
                    &words::report_all(EN, count),
                    Handler::Open(format!(
                        "money/report/{}/{currency}/all/{}/{}",
                        self.category, found.summary.from_day, found.summary.to_day
                    )),
                )
                .chevron()
                .into_block(),
            );
        }
        Some(
            blocks::section(&mut b.sel, "section/largest", &words::report_largest(EN))
                .blocks(rows)
                .into_block(),
        )
    }
}

impl RoomScreen for CategoryRoom {
    fn key(&self) -> String {
        self.key.clone()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let key = self.key();
        self.shown = None;
        let content = title_of(b, &self.category)
            .and_then(|title| self.content(b).map(|content| (title, content)));
        let page =
            room(wire::RoomKind::PushedPage, &key).back(&mut b.sel, &words::report_title(EN));
        match content {
            Ok((title, (span, content))) => {
                let mut page = page.title(&title).subtitle(&span);
                if self.shown.is_some() {
                    page = share_key(page, b);
                }
                self.title = title;
                page.ready(content)
            }
            Err(refused) => page.title(&words::report_title(EN)).failed(
                &mut b.sel,
                &refused.0,
                &shared::kit_retry(EN),
            ),
        }
        .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if tag == "share" {
            let today = e.door.today();
            let table = self
                .shown
                .as_ref()
                .and_then(|found| self.table(&span(&found.summary, &today)));
            return send(e, table, &self.title);
        }
        self.view.on(tag, input);
        Outcome::default()
    }
}

struct PaymentsRoom {
    category: String,
    currency: String,
    from: String,
    to: String,
    title: String,
    loaded: usize,
}

impl PaymentsRoom {
    fn content(&self, b: &mut Build<'_>) -> Result<(String, Vec<wire::RoomBlock>), Refused> {
        let title = match self.category.as_str() {
            _ if !self.title.is_empty() => self.title.clone(),
            ALL => words::report_payments(EN),
            category => title_of(b, category)?,
        };
        let none = self.category == NONE;
        let args = Args::new()
            .day("from_day", &self.from)
            .day("to_day", &self.to)
            .text("account_id", "")
            .text(
                "category_id",
                if matches!(self.category.as_str(), NONE | ALL) {
                    ""
                } else {
                    &self.category
                },
            )
            .int("pending_only", 0)
            .int("uncategorized_only", i64::from(none))
            .int("transfers_only", 0)
            .text("title", self.title.to_lowercase());
        let found = b.reload(&reads::TXN_ACTIVITY_FILTERED, &args, self.loaded)?;
        let today = b.door.today();
        let more = found.next.is_some();
        let rows: Vec<wire::RoomBlock> = found
            .rows
            .iter()
            .filter(|txn| {
                txn.currency == self.currency
                    && txn.amount_minor < 0
                    && !txn.transfer
                    && txn.status == "posted"
            })
            .map(|txn| {
                dated_look(
                    &mut b.sel,
                    &format!("txn/{}", txn.id),
                    txn,
                    Handler::Open(format!("money/txn/{}", txn.id)),
                    &today,
                )
                .into_block()
            })
            .collect();
        let mut section = blocks::section(&mut b.sel, "section/payments", "").blocks(rows);
        if more {
            section = section.next_page(&mut b.sel, "section/payments/next");
        }
        Ok((title, vec![section.into_block()]))
    }
}

impl RoomScreen for PaymentsRoom {
    fn key(&self) -> String {
        payments(
            Some(&self.category),
            &self.currency,
            &self.from,
            &self.to,
            (!self.title.is_empty()).then_some(self.title.as_str()),
        )
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let content = self.content(b);
        let span = civil::days(EN, &self.from, &self.to, &b.door.today());
        let page = room(wire::RoomKind::PushedPage, &self.key())
            .subtitle(&span)
            .back(&mut b.sel, &words::report_title(EN));
        match content {
            Ok((title, content)) => page.title(&title).ready(content),
            Err(refused) => page.title(&words::report_title(EN)).failed(
                &mut b.sel,
                &refused.0,
                &shared::kit_retry(EN),
            ),
        }
        .build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag == "section/payments/next" {
            self.loaded = self.loaded.max(50) + 50;
        }
        Outcome::default()
    }
}
