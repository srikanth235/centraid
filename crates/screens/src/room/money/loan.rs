use centraid_domain::apps::money::repeats::{Mode, REPEATS, Repeat};
use centraid_vault::commands::loan::{Loan, Payoff, Projection, Terms};

use super::super::blocks;
use super::super::door::Refused;
use super::super::form::{self, Explicit, Save};
use super::super::frame::room;
use super::super::money_metrics::{Plans, plans_swap, plans_switch};
use super::super::screen::{Build, Event, Input, Nav, Outcome, RoomScreen};
use super::super::selector::{Act, Handler};
use super::entry::about_minor;
use super::*;
use crate::kit::civil;

pub(in super::super) const LOANS_PAGE: &str = "money/loans";
const NEW_LOAN: &str = "money/account/new/loan";

pub(super) fn resolve(rest: &str) -> Option<Box<dyn RoomScreen>> {
    let (id, verb) = rest.split_once('/')?;
    Some(match verb {
        "loan" if id == "new" => Box::new(AccountForm {
            account_type: AccountType::Loan.as_str().to_owned(),
            route: NEW_LOAN,
            ..AccountForm::default()
        }),
        "loan" => Box::new(TermsForm {
            id: id.to_owned(),
            ..TermsForm::default()
        }),
        "loan/pay" => Box::new(PaySheet {
            id: id.to_owned(),
            ..PaySheet::default()
        }),
        "loan/repeat" => Box::new(repeat::RepeatFrom::loan(id)),
        _ => return None,
    })
}

pub(super) fn is_loan(kind: &str) -> bool {
    kind == AccountType::Loan.as_str()
}

fn about(text: &str) -> String {
    fill(&words::about(EN), &[("amount", text)])
}

fn about_money(minor: i128, currency: &str) -> String {
    i64::try_from(minor).map_or_else(
        |_| words::not_available(EN),
        |minor| about(&about_minor(minor, currency)),
    )
}

fn rate_words(bps: i64) -> String {
    let (whole, part) = (bps / 100, bps % 100);
    match (part, part % 10) {
        (0, _) => whole.to_string(),
        (_, 0) => format!("{whole}.{}", part / 10),
        _ => format!("{whole}.{part:02}"),
    }
}

/// A yearly rate as typed, in hundredths of a percent.
fn rate_bps(typed: &str) -> Option<i64> {
    let typed = typed.trim().trim_end_matches('%').trim_end();
    let (whole, part) = typed.split_once('.').unwrap_or((typed, ""));
    let digits = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());
    if (whole.is_empty() && part.is_empty())
        || whole.len() > 3
        || part.len() > 2
        || !digits(whole)
        || !digits(part)
    {
        return None;
    }
    let whole: i64 = if whole.is_empty() {
        0
    } else {
        whole.parse().ok()?
    };
    let part: i64 = format!("{part:0<2}").parse().ok()?;
    Some(whole * 100 + part)
}

pub(super) fn standing(b: &mut Build<'_>, id: &str, day: &str) -> Result<Option<Loan>, Refused> {
    Ok(
        b.run(&reads::LOAN, &Args::new().text("id", id).day("day", day))?
            .rows
            .into_iter()
            .next(),
    )
}

fn along(terms: &Terms, owed: i64) -> u32 {
    let paid = i128::from((terms.first_minor - owed).max(0));
    u32::try_from(paid * 10_000 / i128::from(terms.first_minor.max(1))).unwrap_or(10_000)
}

fn paid_words(loan: &Loan, terms: &Terms, plan: &Projection) -> String {
    if plan.still_to_pay_minor == 0 {
        return words::loan_done(EN);
    }
    fill(
        &words::loan_paid_of(EN),
        &[
            ("paid", &fmt_minor(plan.paid_minor, &loan.currency)),
            ("first", &fmt_minor(terms.first_minor, &loan.currency)),
        ],
    )
}

fn ends(plan: &Payoff) -> String {
    about(&civil::month_year(EN, &plan.last_on))
}

fn paying(b: &mut Build<'_>, id: &str) -> Result<Option<Repeat>, Refused> {
    Ok(read_all_app_pages(b, &REPEATS)?
        .into_iter()
        .find(|repeat| repeat.to_account_id.as_deref() == Some(id)))
}

fn figures(
    b: &mut Build<'_>,
    loan: &Loan,
    terms: &Terms,
    plan: &Payoff,
    held: Option<wire::RoomBlock>,
    today: &str,
) -> wire::RoomBlock {
    let next = fill(
        &words::loan_next_note(EN),
        &[
            ("day", &civil::short(EN, &plan.next_on, today)),
            ("account", loan.payer_title.as_deref().unwrap_or_default()),
        ],
    );
    let rate = fill(
        &words::loan_rate_note(EN),
        &[("rate", &rate_words(terms.annual_rate_bps))],
    );
    let left = about_money(plan.interest_minor, &loan.currency);
    let rows = [
        (
            "next",
            words::loan_next(EN),
            next,
            fmt_minor(plan.next.amount_minor, &loan.currency),
        ),
        (
            "interest",
            words::loan_next_interest(EN),
            rate,
            about_money(i128::from(plan.next.interest_minor), &loan.currency),
        ),
        ("left", words::loan_interest_left(EN), String::new(), left),
        ("ends", words::loan_ends(EN), String::new(), ends(plan)),
    ]
    .map(|(id, label, meta, value)| {
        blocks::still_row(&mut b.sel, &format!("loan/figure/{id}"), &label)
            .meta(&meta)
            .amount(&value, wire::RoomTone::Neutral)
            .into_block()
    });
    blocks::section(&mut b.sel, "section/loan/figures", "")
        .blocks(rows.into_iter().chain(held))
        .into_block()
}

fn faster(loan: &Loan, plan: &Projection) -> Option<String> {
    let sooner = plan.with_extra.as_ref()?;
    let months = u64::try_from(plan.months_saved?).ok()?;
    let end = civil::month_year(EN, &sooner.last_on);
    let saved = i64::try_from(plan.interest_saved_minor?).ok()?;
    let saved = about_minor(saved, &loan.currency);
    if months == 0 {
        return Some(fill(
            &words::loan_faster_same(EN),
            &[("month", &end), ("saved", &saved)],
        ));
    }
    Some(fill(
        &words::loan_faster(EN, months),
        &[("month", &end), ("saved", &saved)],
    ))
}

pub(super) fn top(
    b: &mut Build<'_>,
    id: &str,
    extra: &TypedMoney,
) -> Result<Vec<wire::RoomBlock>, Refused> {
    let today = b.door.today();
    let Some(loan) = standing(b, id, &today)? else {
        return Ok(Vec::new());
    };
    let page = format!("money/account/{id}");
    let owed = loan.still_to_pay_minor();
    let mut figure = wire::RoomFigure {
        label: words::loan_left(EN),
        value: owed.map_or_else(
            || words::not_available(EN),
            |owed| fmt_minor(owed, &loan.currency),
        ),
        ..wire::RoomFigure::default()
    };
    let step = |b: &mut Build<'_>, id: &str, title: &str, meta: &str, open: String| {
        blocks::row(&mut b.sel, id, title, Handler::Open(open))
            .meta(meta)
            .chevron()
            .into_block()
    };
    let alone = |b: &mut Build<'_>, step: wire::RoomBlock| {
        blocks::section(&mut b.sel, "section/loan/step", "")
            .block(step)
            .into_block()
    };
    let Some(owed) = owed else {
        let step = step(
            b,
            "loan/owed",
            &words::loan_add_owed(EN),
            &words::loan_add_owed_meta(EN),
            format!("{page}/edit"),
        );
        return Ok(vec![blocks::figure_block(figure), alone(b, step)]);
    };
    let Some(terms) = loan.terms.clone() else {
        let step = step(
            b,
            "loan/terms",
            &words::loan_terms(EN),
            &words::loan_terms_meta(EN),
            format!("{page}/loan"),
        );
        return Ok(vec![blocks::figure_block(figure), alone(b, step)]);
    };
    figure.plan_bp = Some(along(&terms, owed));
    let extra_minor = extra.minor(&loan.currency).filter(|minor| *minor >= 0);
    let projected = loan
        .project(0)
        .and_then(|plan| match extra_minor.filter(|minor| *minor > 0) {
            Some(minor) => loan.project(minor),
            None => Ok(plan),
        });
    let Ok(Some(plan)) = projected else {
        let step = step(
            b,
            "loan/terms",
            &words::loan_terms(EN),
            &words::loan_never(EN),
            format!("{page}/loan"),
        );
        return Ok(vec![blocks::figure_block(figure), alone(b, step)]);
    };
    figure.caption = paid_words(&loan, &terms, &plan);
    let mut content = vec![blocks::figure_block(figure)];
    let Some(scheduled) = &plan.scheduled else {
        return Ok(content);
    };
    let held = paying(b, id)?;
    let mut keys = vec![wire::RoomAction {
        primary: true,
        ..blocks::action(
            &mut b.sel,
            "loan/pay",
            &words::loan_record(EN),
            "",
            Handler::Open(format!("{page}/loan/pay")),
        )
    }];
    if held.is_none() {
        keys.push(blocks::action(
            &mut b.sel,
            "loan/repeat",
            &words::loan_repeat(EN),
            "",
            Handler::Open(format!("{page}/loan/repeat")),
        ));
    }
    content.push(blocks::action_pills(keys));
    let held = held.map(|held| {
        let mode = match held.term.mode {
            Mode::Auto => words::loan_repeat_auto(EN),
            Mode::Ask => words::loan_repeat_ask(EN),
        };
        let amount = fmt_minor(
            held.term.payment.amount_minor.saturating_abs(),
            &held.currency,
        );
        step(
            b,
            "loan/repeats",
            &fill(
                &words::loan_repeats(EN),
                &[("repeat", &repeat_words(&held.term.rrule).to_lowercase())],
            ),
            &format!("{amount} · {mode}"),
            format!("money/repeat/{}", held.id),
        )
    });
    content.push(figures(b, &loan, &terms, scheduled, held, &today));
    let field = extra
        .field(&mut b.sel, "extra", &words::loan_extra(EN), &loan.currency)
        .build();
    let said = faster(&loan, &plan).unwrap_or_else(|| words::loan_if_more_hint(EN));
    let more = vec![
        blocks::quiet(&said),
        form::form(vec![field], Vec::new(), Save::None),
    ];
    content.push(
        blocks::section(&mut b.sel, "section/loan/extra", &words::loan_if_more(EN))
            .blocks(more)
            .into_block(),
    );
    content.push(blocks::footnote(&words::loan_note(EN)));
    Ok(content)
}

pub(super) struct LoansRoom;

impl LoansRoom {
    fn line(b: &mut Build<'_>, loan: &Loan, today: &str) -> wire::RoomBlock {
        let owed = loan.still_to_pay_minor();
        let plan = loan.project(0).ok().flatten();
        let meta = match (&loan.terms, owed, &plan) {
            (_, None, _) => words::loan_add_owed(EN),
            (None, Some(_), _) => words::loan_terms_meta(EN),
            (Some(_), Some(0), _) => words::loan_done(EN),
            (Some(_), _, Some(plan)) => plan.scheduled.as_ref().map_or_else(
                || words::loan_done(EN),
                |scheduled| {
                    fill(
                        &words::loan_line(EN),
                        &[
                            (
                                "amount",
                                &fmt_minor(scheduled.next.amount_minor, &loan.currency),
                            ),
                            ("day", &civil::short_in_line(EN, &scheduled.next_on, today)),
                            ("month", &civil::month_year(EN, &scheduled.last_on)),
                        ],
                    )
                },
            ),
            (Some(_), _, None) => words::loan_never(EN),
        };
        let shown = owed.map_or_else(
            || words::not_available(EN),
            |owed| fmt_minor(owed, &loan.currency),
        );
        let mut row = blocks::row(
            &mut b.sel,
            &format!("loan/{}", loan.id),
            &loan.title,
            Handler::Open(format!("money/account/{}", loan.id)),
        )
        .meta(&meta)
        .amount(&shown, wire::RoomTone::Neutral);
        if let (Some(terms), Some(owed)) = (&loan.terms, owed) {
            row = row.plan(&words::loan_to_pay(EN), along(terms, owed));
        }
        row.into_block()
    }

    fn content(b: &mut Build<'_>) -> Result<Vec<wire::RoomBlock>, Refused> {
        let today = b.door.today();
        let loans = read_all_pages(b, &reads::LOANS, Args::new().day("day", &today))?;
        let mut content = vec![plans_switch(&mut b.sel, Plans::Loans)];
        if loans.is_empty() {
            content.push(blocks::empty(
                glyph("Card", "app.money"),
                &words::loans_empty(EN),
                None,
            ));
            return Ok(content);
        }
        let rows: Vec<wire::RoomBlock> = loans
            .iter()
            .map(|loan| Self::line(b, loan, &today))
            .collect();
        content.push(
            blocks::section(&mut b.sel, "section/loans", "")
                .blocks(rows)
                .into_block(),
        );
        content.push(blocks::footnote(&words::loan_note(EN)));
        Ok(content)
    }
}

impl RoomScreen for LoansRoom {
    fn key(&self) -> String {
        LOANS_PAGE.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let content = Self::content(b);
        let page = room(wire::RoomKind::PushedPage, LOANS_PAGE)
            .title(&words::more_plans(EN))
            .back(&mut b.sel, &words::title(EN));
        match content {
            Ok(content) => page
                .key(
                    &mut b.sel,
                    "key/add",
                    wire::RoomKeyRole::Add,
                    "Plus",
                    &words::loan_new(EN),
                    Handler::Open(NEW_LOAN.to_owned()),
                )
                .ready(content),
            Err(refused) => page.failed(&mut b.sel, &refused.0, &shared::kit_retry(EN)),
        }
        .build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        plans_swap(tag, input, Plans::Loans).unwrap_or_default()
    }
}

#[derive(Default)]
struct TermsForm {
    id: String,
    loan: Option<Loan>,
    accounts: Vec<reads::AccountSummary>,
    fields: Fields,
    first: TypedMoney,
    payment: TypedMoney,
    day: i64,
    payer: String,
    dirty: bool,
}

impl TermsForm {
    fn load(&mut self, b: &mut Build<'_>) -> Result<(), String> {
        let today = b.door.today();
        let loan = standing(b, &self.id, &today)
            .map_err(|refused| refused.0)?
            .ok_or_else(|| words::account_not_found(EN))?;
        self.accounts = read_all_app_pages(b, &reads::ACCOUNTS).map_err(|refused| refused.0)?;
        self.accounts
            .retain(|account| account.currency == loan.currency && !owes(&account.account_type));
        self.day = 1;
        if let Some(terms) = &loan.terms {
            self.first = TypedMoney::of(terms.first_minor, &loan.currency);
            self.payment = TypedMoney::of(terms.payment_minor, &loan.currency);
            self.day = terms.payment_day;
            self.payer = terms.paying_account_id.clone().unwrap_or_default();
            self.fields
                .set_str("rate", &rate_words(terms.annual_rate_bps));
        } else if let [only] = &*self.accounts {
            self.payer.clone_from(&only.id);
        }
        self.loan = Some(loan);
        Ok(())
    }

    fn terms(&self) -> Option<Terms> {
        let currency = &self.loan.as_ref()?.currency;
        let typed = |money: &TypedMoney| money.minor(currency).filter(|minor| *minor > 0);
        Some(Terms {
            first_minor: typed(&self.first)?,
            annual_rate_bps: rate_bps(self.fields.value("rate")?)?,
            payment_minor: typed(&self.payment)?,
            payment_day: self.day,
            paying_account_id: Some(self.payer.clone()).filter(|payer| !payer.is_empty()),
        })
    }

    /// Why this payment would never clear the loan, with the interest it has to beat.
    fn never_clears(&self) -> Option<String> {
        let (loan, terms) = (self.loan.as_ref()?, self.terms()?);
        let owed = loan
            .still_to_pay_minor()
            .filter(|owed| *owed > 0)
            .unwrap_or(terms.first_minor);
        if terms.instalment(owed, 0).is_ok() {
            return None;
        }
        let interest = Terms {
            payment_minor: i64::MAX,
            ..terms
        }
        .instalment(owed, 0)
        .ok()?
        .interest_minor;
        Some(fill(
            &words::loan_too_small(EN),
            &[("interest", &about_minor(interest, &loan.currency))],
        ))
    }

    fn fields(&mut self, b: &mut Build<'_>, currency: &str) -> Vec<wire::RoomField> {
        let first = self
            .first
            .field(&mut b.sel, "first", &words::loan_first(EN), currency)
            .required()
            .build();
        let wrong = self
            .fields
            .value("rate")
            .is_some_and(|typed| !typed.trim().is_empty() && rate_bps(typed).is_none());
        let mut rate = form::text(
            &mut b.sel,
            &mut self.fields,
            "rate",
            &words::loan_rate(EN),
            wire::RoomTextKind::Number,
            "",
            7,
        )
        .suffix("%")
        .required();
        if wrong {
            rate = rate.error(&words::loan_rate_wrong(EN));
        }
        let mut payment = self
            .payment
            .field(&mut b.sel, "payment", &words::loan_payment(EN), currency)
            .required();
        if let Some(why) = self.never_clears() {
            payment = payment.error(&why);
        }
        let mut payment = payment.build();
        payment.starts_group = true;
        let mut day = form::choice(
            &mut b.sel,
            "day",
            &words::loan_day(EN),
            wire::RoomChoiceStyle::Menu,
            (1..=31)
                .map(|day: u32| {
                    blocks::option(
                        &day.to_string(),
                        &fill(&words::repeat_the(EN), &[("day", &civil::ordinal(day))]),
                        i64::from(day) == self.day,
                    )
                })
                .collect(),
        );
        if self.day > 28 {
            day = day.hint(&words::repeat_short_month(EN));
        }
        let payer = form::choice(
            &mut b.sel,
            "payer",
            &words::loan_from(EN),
            wire::RoomChoiceStyle::Menu,
            or_choose(
                self.accounts
                    .iter()
                    .map(|account| {
                        blocks::option(&account.id, &account.title, account.id == self.payer)
                    })
                    .collect(),
            ),
        )
        .required()
        .build();
        vec![first, rate.build(), payment, day.build(), payer]
    }

    fn save(&self, e: &mut Event<'_>, clear: bool) -> Outcome {
        let Some(loan) = &self.loan else {
            return Outcome::default();
        };
        let mut input = json!({ "id": self.id, "expected_rev": loan.revision });
        let said = if clear {
            input["clear"] = json!(true);
            words::loan_terms_removed(EN)
        } else {
            let Some(terms) = self.terms() else {
                return Outcome::default();
            };
            input["terms"] = terms.input(&loan.currency);
            words::loan_terms_saved(EN)
        };
        match e.door.act(&Act::new("account.set_loan", input)) {
            Ok(done) => Outcome {
                nav: Nav::Pop,
                ..Outcome::done(&said, done.undo)
            },
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

impl RoomScreen for TermsForm {
    fn key(&self) -> String {
        format!("money/account/{}/loan", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let frame = |key: &str| room(wire::RoomKind::Editor, key).title(&words::loan_terms(EN));
        let key = self.key();
        if self.loan.is_none()
            && let Err(why) = self.load(b)
        {
            return frame(&key)
                .failed(&mut b.sel, &why, &shared::kit_retry(EN))
                .build();
        }
        let (currency, held) = self.loan.as_ref().map_or_else(Default::default, |loan| {
            (loan.currency.clone(), loan.terms.is_some())
        });
        let fields = self.fields(b, &currency);
        let ready = self
            .terms()
            .is_some_and(|terms| terms.paying_account_id.is_some())
            && self.never_clears().is_none();
        let save = Save::Explicit(form::explicit(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("save".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
                save_enabled: ready,
                dirty: self.dirty,
                drafted: false,
            },
        ));
        let mut content = vec![form::ready_to_type(
            form::stacked(form::form(fields, Vec::new(), save)),
            !held,
        )];
        if held {
            content.push(blocks::action_stack(vec![blocks::destructive(
                &mut b.sel,
                "loan/clear",
                &words::loan_terms_remove(EN),
                "",
                Handler::Tag("clear".to_owned()),
            )]));
        }
        content.push(blocks::footnote(&words::loan_terms_note(EN)));
        frame(&key).ready(content).build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        let currency = self
            .loan
            .as_ref()
            .map(|loan| loan.currency.clone())
            .unwrap_or_default();
        match (tag, input) {
            ("first", input) => self.first.take(input, &currency),
            ("payment", input) => self.payment.take(input, &currency),
            ("rate", Input::Text(text)) => self.fields.set_str("rate", text),
            ("day", Input::Option(day)) => self.day = day.parse().unwrap_or(self.day),
            ("payer", Input::Option(id)) => self.payer.clone_from(id),
            ("save", _) => return self.save(e, false),
            ("clear", _) => return self.save(e, true),
            _ => return Outcome::default(),
        }
        self.dirty = true;
        Outcome::default()
    }
}

#[derive(Default)]
struct PaySheet {
    id: String,
    day: String,
    loan: Option<Loan>,
    extra: TypedMoney,
    dirty: bool,
}

impl PaySheet {
    fn day_error(&self) -> Option<String> {
        let loan = self.loan.as_ref()?;
        if loan
            .paid_through
            .as_deref()
            .is_some_and(|paid| self.day.get(..7) == Some(paid))
        {
            return Some(fill(
                &words::loan_paid_month(EN),
                &[("month", &civil::month_of(EN, &self.day))],
            ));
        }
        loan.opening_on
            .as_deref()
            .is_some_and(|open| open >= self.day.as_str())
            .then(|| words::loan_before_opening(EN))
    }

    fn split(&self) -> Option<String> {
        let loan = self.loan.as_ref()?;
        let extra = if self.extra.empty() {
            0
        } else {
            self.extra
                .minor(&loan.currency)
                .filter(|minor| *minor >= 0)?
        };
        let part = loan
            .terms
            .as_ref()?
            .instalment(loan.still_to_pay_minor()?, extra)
            .ok()?;
        let money = |minor| fmt_minor(minor, &loan.currency);
        Some(fill(
            &words::loan_split(EN),
            &[
                ("amount", &money(part.amount_minor)),
                ("account", loan.payer_title.as_deref().unwrap_or_default()),
                (
                    "principal",
                    &about_minor(part.principal_minor, &loan.currency),
                ),
                (
                    "interest",
                    &about_minor(part.interest_minor, &loan.currency),
                ),
            ],
        ))
    }

    fn save(&self, e: &mut Event<'_>) -> Outcome {
        let Some(loan) = &self.loan else {
            return Outcome::default();
        };
        let (Some(owed), Some(_), None) =
            (loan.still_to_pay_minor(), self.split(), self.day_error())
        else {
            return Outcome::default();
        };
        let mut input = json!({
            "id": self.id,
            "expected_rev": loan.revision,
            "expected_owed": money_input::decimal(owed, &loan.currency),
            "posted_on": self.day,
        });
        if let Some(extra) = self.extra.minor(&loan.currency) {
            input["extra"] = json!(money_input::decimal(extra, &loan.currency));
        }
        match e.door.act(&Act::new("transaction.pay_loan", input)) {
            Ok(done) => Outcome {
                nav: Nav::Pop,
                ..Outcome::done(&words::loan_recorded(EN), done.undo)
            },
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

impl RoomScreen for PaySheet {
    fn key(&self) -> String {
        format!("money/account/{}/loan/pay", self.id)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let key = self.key();
        let frame = room(wire::RoomKind::Sheet, &key).title(&words::loan_record(EN));
        if self.day.is_empty() {
            self.day = b.door.today();
        }
        if self.loan.as_ref().is_none_or(|loan| loan.as_of != self.day) {
            match standing(b, &self.id, &self.day) {
                Ok(Some(loan)) => self.loan = Some(loan),
                Ok(None) => {
                    return frame
                        .failed(
                            &mut b.sel,
                            &words::account_not_found(EN),
                            &shared::kit_retry(EN),
                        )
                        .build();
                }
                Err(refused) => {
                    return frame
                        .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                        .build();
                }
            }
        }
        let currency = self
            .loan
            .as_ref()
            .map(|loan| loan.currency.clone())
            .unwrap_or_default();
        let wrong = self.day_error();
        let mut day = form::moment(
            &mut b.sel,
            b.door,
            "day",
            &words::field_date(EN),
            form::When::Day(&self.day),
        );
        if let Some(why) = &wrong {
            day = day.error(why);
        }
        let extra = self
            .extra
            .field(&mut b.sel, "extra", &words::loan_extra_once(EN), &currency)
            .build();
        let split = self.split();
        let save = Save::Explicit(form::done(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_save(EN),
                save: Handler::Tag("save".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
                save_enabled: split.is_some() && wrong.is_none(),
                dirty: self.dirty,
                drafted: false,
            },
        ));
        let mut content = vec![form::form(vec![day.build(), extra], Vec::new(), save)];
        if wrong.is_none() {
            content.extend(split.map(|line| blocks::quiet(&line)));
        }
        content.push(blocks::footnote(&words::loan_split_note(EN)));
        frame.ready(content).build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match (tag, input) {
            ("day", Input::Moment(day)) => self.day.clone_from(day),
            ("extra", input) => {
                if let Some(loan) = &self.loan {
                    self.extra.take(input, &loan.currency);
                }
            }
            ("save", _) => return self.save(e),
            _ => return Outcome::default(),
        }
        self.dirty = true;
        Outcome::default()
    }
}
