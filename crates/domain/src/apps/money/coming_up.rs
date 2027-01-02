use std::collections::{BTreeMap, BTreeSet};

use rusqlite::Row;

use super::repeats::{
    Mode, RepeatWindow, bill_days, linked_bills, payment_days, repeat_columns, repeat_joins,
    repeat_window,
};
use super::{
    RecurringAccumulator, RecurringCadence, RecurringCandidate, RecurringObservation, payee_key,
};
use crate::apps::id;
use crate::read::{
    Args, DEFAULT_PAGE, ParamTy, Read, ReadDecl, ReadError, Reader, Shape, desc, desc_id, param,
    read,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Repeat {
        id: String,
        revision: i64,
        mode: Mode,
        rrule: String,
        source_id: Option<String>,
    },
    Estimate {
        source_id: String,
        cadence: RecurringCadence,
        occurrences: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpcomingPayment {
    pub day: String,
    pub account_id: String,
    pub title: String,
    pub currency: String,
    pub amount_minor: i64,
    pub to_account_id: Option<String>,
    pub to_currency: Option<String>,
    pub to_amount_minor: Option<i64>,
    pub source: Source,
    pub linked_bill: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Flow {
    pub incoming_minor: Option<i128>,
    pub outgoing_minor: Option<i128>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComingUp {
    pub through: String,
    pub payments: Vec<UpcomingPayment>,
    pub totals: BTreeMap<String, Flow>,
}

pub(super) enum Input {
    Plan(Box<RepeatWindow>, Option<(String, i64)>),
    Statement(String, RecurringObservation, BTreeSet<String>),
}

impl Input {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        if row.get::<_, Option<i64>>("head")?.is_some() {
            let title: Option<String> = row.get("source_title")?;
            let amount = row.get("source_amount_minor")?;
            return Ok(Self::Plan(
                Box::new(RepeatWindow::of(row)?),
                title.zip(amount),
            ));
        }
        Ok(Self::Statement(
            id(row, "account_id")?,
            RecurringObservation {
                id: id(row, "sort_id")?,
                payee: row.get("title")?,
                currency: row.get("currency")?,
                amount_minor: row.get("amount_minor")?,
                day: row.get("sort_day")?,
            },
            bill_days(row.get::<_, Option<String>>("linked_bills")?.as_deref()),
        ))
    }
}

pub(super) const COMING_UP: Read<Input> = read(
    ReadDecl {
        name: "money.coming_up",
        shape: Shape::PagedList,
        sql: concat!(
            "SELECT t.effective_on || ':' || t.revision AS sort_day, t.repeat_id AS sort_id, ",
            repeat_columns!(),
            repeat_window!(":today", ":to_day"),
            ", source.title AS source_title, original.amount_minor AS source_amount_minor ",
            repeat_joins!(
                "LEFT JOIN txn original ON original.id=r.source_id
                 LEFT JOIN entity source ON source.id=original.id AND source.deleted_at IS NULL"
            ),
            "AND t.effective_on || ':' || t.revision <= min(:after_day, :to_day || '~')
             AND (t.effective_on || ':' || t.revision, t.repeat_id)<(:after_day,:after_id)
             AND t.starts_on<=:to_day
             AND (r.stopped_on IS NULL OR r.stopped_on>:today)
             AND NOT EXISTS (SELECT 1 FROM money_repeat_term newer
                   WHERE newer.repeat_id=t.repeat_id
                   AND (newer.effective_on,newer.revision)>(t.effective_on,t.revision)
                   AND newer.effective_on<=max(:today,t.effective_on))
             UNION ALL
             SELECT s.posted_on, s.id,
                    NULL, NULL, NULL, NULL, NULL, NULL, payee.title, NULL,
                    s.amount_minor, NULL, NULL, NULL, s.account_id, NULL, NULL,
                    bank.currency, NULL, NULL, NULL, NULL, NULL, ",
            linked_bills!("s.id", ":today", ":to_day"),
            ", NULL, NULL
              FROM txn s INDEXED BY txn_by_day
              CROSS JOIN entity payee ON payee.id=s.id
              CROSS JOIN account bank ON bank.id=s.account_id
              CROSS JOIN entity owner ON owner.id=bank.id
              WHERE s.posted_on BETWEEN date(:today,'-90 days') AND :today
                AND (s.posted_on,s.id)<(:after_day,:after_id)
                AND s.entered='statement' AND s.status='posted' AND s.amount_minor<0
                AND payee.deleted_at IS NULL AND owner.deleted_at IS NULL
                AND NOT EXISTS (SELECT 1 FROM transfer pair WHERE pair.outflow_id=s.id)
              ORDER BY sort_day DESC,sort_id DESC LIMIT :n"
        ),
        params: &[param("today", ParamTy::Day), param("to_day", ParamTy::Day)],
        reads: &[
            "money_repeat",
            "money_repeat_term",
            "money_repeat_day",
            "account",
            "txn",
            "transfer",
        ],
        across: &["entity", "edge", "task", "grouping", "reminder"],
        bound: DEFAULT_PAGE,
        cursor: &[
            desc("sort_day", "after_day"),
            desc_id("sort_id", "after_id"),
        ],
    },
    Input::of,
);

/// What [`coming_up`] reads, for a page that builds from it.
pub const DECL: &ReadDecl = &COMING_UP.decl;

type Charge = (String, String, i64);

#[derive(Default)]
struct Evidence {
    scheduled: bool,
    bills: BTreeSet<String>,
    last_month_day: i64,
}

#[derive(Default)]
struct Forecast {
    accounts: BTreeMap<String, RecurringAccumulator>,
    charges: BTreeMap<Charge, Evidence>,
    payments: Vec<UpcomingPayment>,
}

impl Forecast {
    fn push(&mut self, input: Input) {
        match input {
            Input::Plan(plan, source) => {
                let RepeatWindow {
                    repeat,
                    days,
                    linked_bill_days,
                    ..
                } = *plan;
                let payment = repeat.term.payment;
                if payment.amount_minor < 0 && repeat.to_account_id.is_none() {
                    let key = (
                        repeat.account_id.clone(),
                        payee_key(&payment.title),
                        payment.amount_minor,
                    );
                    self.charges.entry(key).or_default().scheduled = true;
                    if let Some((title, amount)) = source {
                        let key = (repeat.account_id.clone(), payee_key(&title), amount);
                        self.charges.entry(key).or_default().scheduled = true;
                    }
                }
                for day in days {
                    self.payments.push(UpcomingPayment {
                        linked_bill: linked_bill_days.contains(&day),
                        day,
                        account_id: repeat.account_id.clone(),
                        title: payment.title.clone(),
                        currency: repeat.currency.clone(),
                        amount_minor: payment.amount_minor,
                        to_account_id: repeat.to_account_id.clone(),
                        to_currency: repeat.to_currency.clone(),
                        to_amount_minor: repeat
                            .to_account_id
                            .as_ref()
                            .map(|_| payment.to_amount_minor.unwrap_or(-payment.amount_minor)),
                        source: Source::Repeat {
                            id: repeat.id.clone(),
                            revision: repeat.revision,
                            mode: repeat.term.mode,
                            rrule: repeat.term.rrule.clone(),
                            source_id: repeat.source_id.clone(),
                        },
                    });
                }
            }
            Input::Statement(account, line, bills) => {
                let key = (account.clone(), payee_key(&line.payee), line.amount_minor);
                let evidence = self.charges.entry(key).or_default();
                evidence.bills.extend(bills);
                if let Some(wall) = centraid_vault::time::zone::parse_wall_iso(&line.day) {
                    evidence.last_month_day = evidence.last_month_day.max(wall.day);
                }
                self.accounts.entry(account).or_default().push_page(&[line]);
            }
        }
    }

    fn finish(mut self, today: &str, through: String) -> ComingUp {
        for (account, rows) in self.accounts {
            for candidate in rows.candidates() {
                let key = (
                    account.clone(),
                    candidate.normalized_payee.clone(),
                    candidate.amount_minor,
                );
                let evidence = &self.charges[&key];
                if evidence.scheduled {
                    continue;
                }
                for day in expected_days(&candidate, evidence, today, &through) {
                    self.payments.push(UpcomingPayment {
                        linked_bill: evidence.bills.contains(&day),
                        day,
                        account_id: account.clone(),
                        title: candidate.display_payee.clone(),
                        currency: candidate.currency.clone(),
                        amount_minor: candidate.amount_minor,
                        to_account_id: None,
                        to_currency: None,
                        to_amount_minor: None,
                        source: Source::Estimate {
                            source_id: candidate.source_id.clone(),
                            cadence: candidate.cadence,
                            occurrences: candidate.occurrences,
                        },
                    });
                }
            }
        }
        self.payments.sort_by(|a, b| {
            (&a.day, &a.title, &a.account_id).cmp(&(&b.day, &b.title, &b.account_id))
        });
        let mut totals: BTreeMap<String, Flow> = BTreeMap::new();
        for row in &mut self.payments {
            let key = (
                row.account_id.clone(),
                payee_key(&row.title),
                row.amount_minor,
            );
            row.linked_bill |= self
                .charges
                .get(&key)
                .is_some_and(|e| e.bills.contains(&row.day));
            if row.to_account_id.is_some() {
                continue;
            }
            let flow = totals.entry(row.currency.clone()).or_default();
            let amount = i128::from(row.amount_minor);
            if amount > 0 {
                *flow.incoming_minor.get_or_insert(0) += amount;
            } else {
                *flow.outgoing_minor.get_or_insert(0) -= amount;
            }
        }
        ComingUp {
            through,
            payments: self.payments,
            totals,
        }
    }
}

fn expected_days(
    candidate: &RecurringCandidate,
    evidence: &Evidence,
    today: &str,
    through: &str,
) -> Vec<String> {
    let last = &candidate.last_day;
    let rule = match candidate.cadence {
        RecurringCadence::Weekly => "FREQ=WEEKLY".to_owned(),
        RecurringCadence::Monthly
            if crate::civil::shift_day(last, 1).is_some_and(|day| day.ends_with("-01")) =>
        {
            format!("FREQ=MONTHLY;BYMONTHDAY={}", evidence.last_month_day)
        }
        RecurringCadence::Monthly => "FREQ=MONTHLY".to_owned(),
    };
    payment_days(&rule, last, today, through, 31)
        .into_iter()
        .filter(|day| day > last)
        .collect()
}

pub fn coming_up(reader: &Reader, today: &str) -> crate::read::error::Result<ComingUp> {
    let through = payment_days("FREQ=MONTHLY;BYMONTHDAY=-1", today, today, "9999-12-31", 1)
        .pop()
        .ok_or_else(|| ReadError::Param {
            read: COMING_UP.decl.name,
            name: "today".to_owned(),
            why: "must be a calendar day",
        })?;
    let mut forecast = Forecast::default();
    let mut args = Args::new().day("today", today).day("to_day", &through);
    loop {
        let page = reader.run(&COMING_UP, &args)?;
        for input in page.rows {
            forecast.push(input);
        }
        let Some(cursor) = page.next else {
            return Ok(forecast.finish(today, through));
        };
        args = args.after(cursor);
    }
}
