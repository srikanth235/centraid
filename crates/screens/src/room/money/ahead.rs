use centraid_domain::apps::money::RecurringCadence;
use centraid_domain::apps::money::coming_up::{self, ComingUp, Source, UpcomingPayment};
use centraid_domain::apps::money::repeats::{Mode, REPEATS, Repeat};
use centraid_domain::apps::reminders;

use super::super::blocks;
use super::super::frame::room;
use super::super::money_metrics::{Plans, open_bills, plans_swap, plans_switch};
use super::super::screen::{Build, Event, Input, Outcome, RoomScreen};
use super::super::selector::{Act, Handler};
use super::*;
use crate::kit::civil;

pub(in super::super) const RECURRING: &str = "money/recurring";

/// What is expected up to the end of the month, the repeats that come after it, and the bill
/// reminders.
pub(in super::super) struct ComingUpRoom;

fn lowered(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_lowercase().chain(letters).collect()
    })
}

struct Names(Vec<reads::AccountSummary>);

impl Names {
    fn of(&self, id: &str) -> &str {
        self.0
            .iter()
            .find(|account| account.id == id)
            .map_or("", |account| account.title.as_str())
    }

    fn payment(&self, title: &str, from: &str, to: Option<&str>) -> String {
        match to {
            Some(to) if title == words::direction_transfer(EN) => fill(
                &words::accounts_between(EN),
                &[("from", self.of(from)), ("to", self.of(to))],
            ),
            _ => title.to_owned(),
        }
    }
}

fn repeat_menu(b: &mut Build<'_>, at: &str, id: &str, revision: i64, day: &str) -> wire::RoomMenu {
    let skip = blocks::menu_item(
        &mut b.sel,
        &format!("{at}/skip"),
        &words::repeat_skip(EN),
        Handler::Act(Act::new(
            "transaction.respond_repeat",
            json!({"id": id, "expected_rev": revision, "day": day, "decision": "skip"}),
        )),
    );
    let change = blocks::menu_item(
        &mut b.sel,
        &format!("{at}/change"),
        &words::repeat_change(EN),
        Handler::Open(format!("money/repeat/{id}")),
    );
    let mut stop = blocks::menu_item(
        &mut b.sel,
        &format!("{at}/stop"),
        &words::repeat_stop(EN),
        Handler::Act(Act::new(
            "transaction.stop_repeat",
            json!({"id": id, "expected_rev": revision}),
        )),
    );
    stop.destructive = true;
    blocks::menu(
        &format!("{at}/menu"),
        vec![blocks::menu_section("", vec![skip, change, stop])],
        &mut b.sel,
    )
}

fn coming_row(
    b: &mut Build<'_>,
    names: &Names,
    payment: &UpcomingPayment,
    today: &str,
) -> wire::RoomBlock {
    let title = names.payment(
        &payment.title,
        &payment.account_id,
        payment.to_account_id.as_deref(),
    );
    let mut meta = vec![civil::short(EN, &payment.day, today)];
    let (open, at) = match &payment.source {
        Source::Repeat {
            id, rrule, mode, ..
        } => {
            meta.push(fill(
                &words::ahead_repeats(EN),
                &[("repeat", &lowered(&repeat_words(rrule)))],
            ));
            if *mode == Mode::Ask {
                meta.push(words::ahead_asks(EN));
            }
            (
                format!("money/repeat/{id}"),
                format!("ahead/{id}/{}", payment.day),
            )
        }
        Source::Estimate {
            source_id, cadence, ..
        } => {
            meta.push(match cadence {
                RecurringCadence::Weekly => words::ahead_looks_weekly(EN),
                RecurringCadence::Monthly => words::ahead_looks_monthly(EN),
            });
            (
                format!("money/txn/{source_id}"),
                format!("ahead/{source_id}/{}", payment.day),
            )
        }
    };
    if payment.linked_bill {
        meta.push(words::ahead_bill(EN));
    }
    let (amount, tone) = if payment.to_account_id.is_some() {
        (
            fmt_minor(payment.amount_minor.saturating_abs(), &payment.currency),
            wire::RoomTone::Neutral,
        )
    } else {
        flow_look(payment.amount_minor, &payment.currency)
    };
    if matches!(payment.source, Source::Estimate { .. }) {
        meta.insert(0, amount.clone());
    }
    let mut row = blocks::row(&mut b.sel, &at, &title, Handler::Open(open)).meta(&meta.join(" · "));
    let menu = match &payment.source {
        Source::Repeat { id, revision, .. } => {
            row = row.amount(&amount, tone);
            repeat_menu(b, &at, id, *revision, &payment.day)
        }
        Source::Estimate {
            source_id, cadence, ..
        } => {
            let (repeat, bill) = match cadence {
                RecurringCadence::Weekly => ("repeat/weekly", "weekly"),
                RecurringCadence::Monthly => ("repeat", "monthly"),
            };
            let repeat = Handler::Open(format!("money/txn/{source_id}/{repeat}"));
            row = row.trailing_key(
                &mut b.sel,
                &format!("{at}/repeat"),
                &words::ahead_repeat_this(EN),
                repeat,
            );
            let bill = blocks::menu_item(
                &mut b.sel,
                &format!("{at}/bill"),
                &words::bill_new(EN),
                Handler::Open(format!("money/bill/{bill}/{source_id}")),
            );
            blocks::menu(
                &format!("{at}/menu"),
                vec![blocks::menu_section("", vec![bill])],
                &mut b.sel,
            )
        }
    };
    row.menu(menu).into_block()
}

fn totals(b: &mut Build<'_>, ahead: &ComingUp, today: &str) -> Vec<wire::RoomBlock> {
    let several = ahead.totals.len() > 1;
    let figures: Vec<wire::RoomBlock> = ahead
        .totals
        .iter()
        .map(|(currency, flow)| {
            let shown = |minor: Option<i128>| {
                minor.map_or_else(
                    || words::ahead_none(EN),
                    |minor| {
                        i64::try_from(minor).map_or_else(
                            |_| words::not_available(EN),
                            |minor| fmt_minor(minor, currency),
                        )
                    },
                )
            };
            let label = |word: String| {
                if several {
                    format!("{word} · {currency}")
                } else {
                    word
                }
            };
            blocks::inline_facts(vec![
                blocks::fact(
                    &label(words::ahead_out(EN)),
                    &shown(flow.outgoing_minor),
                    wire::RoomFactKind::Money,
                ),
                blocks::fact(
                    &label(words::ahead_in(EN)),
                    &shown(flow.incoming_minor),
                    wire::RoomFactKind::Money,
                ),
            ])
        })
        .collect();
    if figures.is_empty() {
        return Vec::new();
    }
    vec![
        blocks::section(
            &mut b.sel,
            "section/ahead/totals",
            &fill(
                &words::ahead_by(EN),
                &[("day", &civil::calendar_date(EN, &ahead.through, today))],
            ),
        )
        .blocks(figures)
        .into_block(),
    ]
}

/// Repeats with nothing left this month, by the day they come back.
fn later(
    b: &mut Build<'_>,
    names: &Names,
    ahead: &ComingUp,
    today: &str,
) -> Result<Vec<wire::RoomBlock>, String> {
    let from = b.door.shift_day(&ahead.through, 1);
    let mut found: Vec<(String, Repeat)> = read_all_app_pages(b, &REPEATS)
        .map_err(|refused| refused.0)?
        .into_iter()
        .filter(|repeat| {
            !ahead.payments.iter().any(
                |payment| matches!(&payment.source, Source::Repeat { id, .. } if *id == repeat.id),
            )
        })
        .filter_map(|repeat| {
            let day = repeat.next_three(&from).into_iter().next()?;
            Some((day, repeat))
        })
        .collect();
    found.sort_by(|(a, one), (b, two)| {
        (a, &one.term.payment.title).cmp(&(b, &two.term.payment.title))
    });
    Ok(found
        .into_iter()
        .map(|(day, repeat)| {
            let at = format!("later/{}", repeat.id);
            let payment = &repeat.term.payment;
            let title = names.payment(
                &payment.title,
                &repeat.account_id,
                repeat.to_account_id.as_deref(),
            );
            let (amount, tone) = if repeat.to_account_id.is_some() {
                (
                    fmt_minor(payment.amount_minor.saturating_abs(), &repeat.currency),
                    wire::RoomTone::Neutral,
                )
            } else {
                flow_look(payment.amount_minor, &repeat.currency)
            };
            let menu = repeat_menu(b, &at, &repeat.id, repeat.revision, &day);
            blocks::row(
                &mut b.sel,
                &at,
                &title,
                Handler::Open(format!("money/repeat/{}", repeat.id)),
            )
            .meta(&format!(
                "{} · {}",
                civil::short(EN, &day, today),
                fill(
                    &words::ahead_repeats(EN),
                    &[("repeat", &lowered(&repeat_words(&repeat.term.rrule)))],
                )
            ))
            .amount(&amount, tone)
            .menu(menu)
            .into_block()
        })
        .collect())
}

impl ComingUpRoom {
    fn bills(b: &mut Build<'_>, today: &str) -> Result<(bool, wire::RoomBlock), String> {
        b.read(&reminders::OPEN_BILLS.decl);
        let bills = open_bills(b.reader().map_err(|refused| refused.0)?)?;
        let alerts = bills.iter().any(|bill| bill.alert);
        let mut rows = Vec::new();
        for bill in bills {
            let mut meta = vec![bill.due.as_deref().map_or_else(
                || words::bill_no_due(EN),
                |due| {
                    let day = b.door.local_day(due);
                    fill(
                        &words::bill_due(EN),
                        &[("day", &civil::short(EN, &day, today))],
                    )
                },
            )];
            if !bill.alert {
                meta.push(words::bill_no_alert(EN));
            }
            if let Some(detail) = bill
                .description
                .as_deref()
                .and_then(|text| text.lines().next())
                .filter(|text| !text.is_empty())
            {
                meta.push(detail.to_owned());
            }
            rows.push(
                blocks::row(
                    &mut b.sel,
                    &format!("bill/{}", bill.id),
                    &bill.title,
                    Handler::Open(format!("reminders/task/{}", bill.id)),
                )
                .meta(&meta.join(" · "))
                .chevron()
                .into_block(),
            );
        }
        rows.push(
            blocks::row(
                &mut b.sel,
                "bill/new",
                &words::bill_new(EN),
                Handler::Open("money/bill/new".to_owned()),
            )
            .chevron()
            .into_block(),
        );
        Ok((
            alerts,
            blocks::section(&mut b.sel, "section/bills", &words::bill_section(EN))
                .blocks(rows)
                .into_block(),
        ))
    }

    fn content(b: &mut Build<'_>) -> Result<Vec<wire::RoomBlock>, String> {
        let today = b.door.today();
        b.read(coming_up::DECL);
        let ahead = coming_up::coming_up(b.reader().map_err(|refused| refused.0)?, &today)
            .map_err(|_| shared::read_failed(EN))?;
        let names = Names(read_all_app_pages(b, &reads::ACCOUNTS).map_err(|refused| refused.0)?);
        let rest = later(b, &names, &ahead, &today)?;
        let (alerts, bills) = Self::bills(b, &today)?;
        let asks = ahead.payments.iter().any(|payment| {
            matches!(
                payment.source,
                Source::Repeat {
                    mode: Mode::Ask,
                    ..
                }
            )
        });
        let mut content = vec![plans_switch(&mut b.sel, Plans::Recurring)];
        content.extend(waiting_row(b));
        if (alerts || asks)
            && let Some(warning) = super::super::notify_words::alert_off(b)
        {
            content.push(warning);
        }
        content.extend(totals(b, &ahead, &today));
        if ahead.payments.is_empty() {
            content.push(blocks::empty(
                blocks::glyph("Repeat", "app.money"),
                &words::ahead_empty(EN),
                None,
            ));
        } else {
            let rows: Vec<wire::RoomBlock> = ahead
                .payments
                .iter()
                .map(|payment| coming_row(b, &names, payment, &today))
                .collect();
            content.push(
                blocks::section(&mut b.sel, "section/ahead", &words::ahead_title(EN))
                    .blocks(rows)
                    .into_block(),
            );
        }
        let held = !ahead.payments.is_empty() || !rest.is_empty();
        if !rest.is_empty() {
            content.push(
                blocks::section(&mut b.sel, "section/later", &words::ahead_later(EN))
                    .blocks(rest)
                    .into_block(),
            );
        }
        if held {
            content.push(blocks::footnote(&words::ahead_hold(EN)));
        }
        content.push(bills);
        Ok(content)
    }
}

impl RoomScreen for ComingUpRoom {
    fn key(&self) -> String {
        RECURRING.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let content = Self::content(b);
        let page = room(wire::RoomKind::PushedPage, RECURRING)
            .title(&words::more_plans(EN))
            .back(&mut b.sel, &words::title(EN));
        match content {
            Ok(content) => page
                .key(
                    &mut b.sel,
                    "key/add",
                    wire::RoomKeyRole::Add,
                    "Plus",
                    &words::repeat_new(EN),
                    Handler::Open(NEW_REPEATING.to_owned()),
                )
                .ready(content),
            Err(why) => page.failed(&mut b.sel, &why, &shared::kit_retry(EN)),
        }
        .build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        super::super::notify_words::alert_settings(tag)
            .or_else(|| plans_swap(tag, input, Plans::Recurring))
            .unwrap_or_default()
    }
}
