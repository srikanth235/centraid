use centraid_domain::apps::money::repeats::{
    self, Mode, REPEAT_BY_ID, Repeat, RepeatWindow, payment_days, repeat_due,
};

use super::super::blocks;
use super::super::form::{self, Explicit, Save};
use super::super::frame::room;
use super::super::mint_uuid_v7;
use super::super::repeat_sheet::{Heard, Payment};
use super::super::screen::{Build, Event, Input, Nav, Outcome, RoomScreen};
use super::super::selector::{Act, Handler, Sel};
use super::*;

pub(in super::super) const DUE: &str = "money/due";
const EVERY: [&str; 3] = ["FREQ=WEEKLY", "FREQ=MONTHLY", "FREQ=YEARLY"];
const DUE_WINDOW: i64 = 364;

pub(super) fn monthly() -> Plan {
    Plan {
        rule: EVERY[1].to_owned(),
        mode: Mode::Auto,
    }
}

pub(in super::super) fn repeat_words(rule: &str) -> String {
    crate::strings::calendar::calendar_repeat_rule(EN, rule)
}

/// The Repeat menu of a payment: the three usual repeats, and the shared sheet for the rest.
pub(super) fn plan_field(sel: &mut Sel, plan: Option<&Plan>, may_stop: bool) -> wire::RoomField {
    let held = plan.map(|plan| plan.rule.as_str());
    let mut options = Vec::new();
    if may_stop {
        options.push(blocks::option(
            "never",
            &words::repeat_never(EN),
            plan.is_none(),
        ));
    }
    options.extend(
        EVERY
            .iter()
            .map(|rule| blocks::option(rule, &repeat_words(rule), held == Some(*rule))),
    );
    let own = held.filter(|rule| !EVERY.contains(rule));
    options.push(blocks::option(
        "custom",
        &own.map_or_else(|| crate::strings::calendar::repeat_custom(EN), repeat_words),
        own.is_some(),
    ));
    let mut field = form::choice(
        sel,
        "repeat",
        &words::field_repeat(EN),
        wire::RoomChoiceStyle::Menu,
        options,
    );
    if let Some(plan) = plan {
        field = field
            .hint(&match plan.mode {
                Mode::Auto => words::repeat_adds(EN),
                Mode::Ask => words::repeat_asks(EN),
            })
            .accessory(blocks::action(
                sel,
                "field/repeat/change",
                &words::repeat_change(EN),
                "",
                Handler::Tag("repeat:open".to_owned()),
            ));
    }
    field.build()
}

pub(super) enum Picked {
    Plan(Option<Plan>),
    Sheet,
}

pub(super) fn pick(plan: Option<&Plan>, tag: &str, input: &Input) -> Option<Picked> {
    match (tag, input) {
        ("repeat:open", _) => Some(Picked::Sheet),
        ("repeat", Input::Option(chosen)) => Some(match chosen.as_str() {
            "never" => Picked::Plan(None),
            "custom" => Picked::Sheet,
            rule => Picked::Plan(Some(Plan {
                rule: rule.to_owned(),
                mode: plan.map_or(Mode::Auto, |plan| plan.mode),
            })),
        }),
        _ => None,
    }
}

fn saved_words(door: &dyn Door, plan: &Plan, starts_on: &str, from: &str) -> String {
    payment_days(&plan.rule, starts_on, from, "9999-12-31", 1)
        .first()
        .map_or_else(
            || words::repeat_saved_last(EN),
            |day| {
                fill(
                    &words::repeat_saved(EN),
                    &[(
                        "day",
                        &crate::kit::civil::short_in_line(EN, day, &door.today()),
                    )],
                )
            },
        )
}

/// The first day a repeat of a payment made on `day` can still land on.
fn after(door: &dyn Door, day: &str) -> String {
    door.shift_day(day, 1).max(door.today())
}

fn term(plan: &Plan, starts_on: &str, payment: &Value) -> Value {
    json!({
        "starts_on": starts_on,
        "rrule": plan.rule,
        "mode": plan.mode,
        "payment": payment,
    })
}

impl TxnForm {
    pub(super) fn repeating() -> Self {
        Self {
            repeating: true,
            plan: Some(monthly()),
            ..Self::new_txn()
        }
    }

    pub(super) fn repeat_field(&self, sel: &mut Sel) -> Option<wire::RoomField> {
        if self.editing_id.is_some() {
            return None;
        }
        Some(plan_field(sel, self.plan.as_ref(), true))
    }

    pub(super) fn on_repeat(
        &mut self,
        e: &mut Event<'_>,
        tag: &str,
        input: &Input,
    ) -> Option<Outcome> {
        if let Some(heard) = RepeatSheet::on(&mut self.sheet, e, tag, input) {
            return Some(match heard {
                Heard::Open(outcome) => *outcome,
                Heard::Payment(plan) => {
                    self.keep_plan(e.door, Some(plan));
                    Outcome::default()
                }
                Heard::Closed | Heard::Rule(..) => Outcome::default(),
            });
        }
        match pick(self.plan.as_ref(), tag, input)? {
            Picked::Plan(plan) => self.keep_plan(e.door, plan),
            Picked::Sheet => {
                let day = self.fields.get_or("date", "").value().trim().to_owned();
                let day = if valid_civil_day(&day) {
                    day
                } else {
                    e.door.today()
                };
                let from = if day > e.door.today() {
                    day.clone()
                } else {
                    after(e.door, &day)
                };
                let plan = self.plan.clone().unwrap_or_else(monthly);
                let title = self.fields.get_or("title", "").value().trim().to_owned();
                let name = if self.transfer.is_some() {
                    words::direction_transfer(EN)
                } else {
                    payee(&title)
                };
                let amount = if self.is_income {
                    flow_look(self.amount_minor, &self.currency).0
                } else {
                    fmt_minor(-self.amount_minor, &self.currency)
                };
                self.sheet = Some(
                    RepeatSheet::open(Some(&plan.rule), &day, &mut e.ui.fields).paying(Payment {
                        name,
                        amount,
                        mode: plan.mode,
                        starts_on: day,
                        from,
                    }),
                );
            }
        }
        Some(Outcome::default())
    }

    fn keep_plan(&mut self, door: &dyn Door, plan: Option<Plan>) {
        self.plan = plan;
        self.title_error = None;
        self.dirty = true;
        self.persist_draft(door);
    }

    /// The payment and its repeat, together. A payment dated ahead is only its repeat, so nothing is
    /// recorded before its day.
    pub(super) fn save_repeating(
        &mut self,
        e: &mut Event<'_>,
        written: Act,
        to: Option<&str>,
        payment: &Value,
    ) -> Outcome {
        let Some(plan) = self.plan.clone() else {
            return Outcome::default();
        };
        let day = self.fields.get_or("date", "").value().trim().to_owned();
        let ahead = day > e.door.today();
        let mut repeat = json!({
            "id": mint_uuid_v7(e.door.now_ms()),
            "account_id": self.account_id,
            "term": term(&plan, &day, payment),
        });
        if let Some(to) = to {
            repeat["to_account_id"] = json!(to);
        }
        if !ahead {
            repeat["source_id"] = written.input["id"].clone();
        }
        let repeat = Act::new("transaction.add_repeat", repeat);
        let acts = if ahead {
            vec![repeat]
        } else {
            vec![written, repeat]
        };
        match e.door.act_together(&acts) {
            Ok(undo) => {
                if plan.mode == Mode::Ask {
                    e.door.want_alerts();
                }
                save_last_used_account(e.door, &self.account_id);
                self.clear_draft(e.door);
                let from = if ahead {
                    day.clone()
                } else {
                    after(e.door, &day)
                };
                Outcome {
                    nav: Nav::Pop,
                    ..Outcome::done(&saved_words(e.door, &plan, &day, &from), undo)
                }
            }
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

pub(super) struct RepeatFrom {
    pub id: String,
    pub loan: bool,
    pub weekly: bool,
    pub sheet: Option<RepeatSheet>,
    pub held: Option<Kept>,
}

pub(super) struct Kept {
    account_id: String,
    to_account_id: Option<String>,
    day: String,
    payment: Value,
}

impl RepeatFrom {
    pub(super) fn of(id: &str, weekly: bool) -> Self {
        Self {
            id: id.to_owned(),
            loan: false,
            weekly,
            sheet: None,
            held: None,
        }
    }

    pub(super) fn loan(id: &str) -> Self {
        Self {
            loan: true,
            ..Self::of(id, false)
        }
    }

    fn load_loan(&mut self, b: &mut Build<'_>) -> Result<(), String> {
        let today = b.door.today();
        let loan = loan::standing(b, &self.id, &today)
            .map_err(|refused| refused.0)?
            .ok_or_else(|| words::account_not_found(EN))?;
        let next = loan
            .project(0)
            .ok()
            .flatten()
            .and_then(|plan| plan.scheduled)
            .map(|plan| plan.next_on);
        let (Some(day), Some(terms)) = (next, &loan.terms) else {
            return Err(words::loan_terms_meta(EN));
        };
        let rule = if terms.payment_day > 28 {
            format!("{};BYMONTHDAY={}", EVERY[1], terms.payment_day)
        } else {
            EVERY[1].to_owned()
        };
        self.sheet = Some(
            RepeatSheet::open(Some(&rule), &day, &mut b.ui.fields).paying(Payment {
                name: loan.title.clone(),
                amount: fmt_minor(terms.payment_minor, &loan.currency),
                mode: Mode::Auto,
                starts_on: day.clone(),
                from: day.clone(),
            }),
        );
        self.held = Some(Kept {
            account_id: terms.paying_account_id.clone().unwrap_or_default(),
            to_account_id: Some(self.id.clone()),
            payment: json!({
                "title": loan.title,
                "amount": money_input::decimal(terms.payment_minor, &loan.currency),
                "flow": "out",
            }),
            day,
        });
        Ok(())
    }

    fn load(&mut self, b: &mut Build<'_>) -> Result<(), String> {
        let txn = b
            .run(&reads::TXN_BY_ID, &Args::new().text("id", &self.id))
            .map_err(|refused| refused.0)?
            .rows
            .into_iter()
            .next()
            .ok_or_else(|| words::txn_not_found(EN))?;
        let args = Args::new().text("txn", &self.id);
        let splits = b
            .run(&reads::TXN_SPLITS, &args)
            .map_err(|refused| refused.0)?
            .rows;
        if splits.len() > 1 {
            return Err(words::repeat_split(EN));
        }
        let pair = b
            .run(&reads::TXN_TRANSFER, &args)
            .map_err(|refused| refused.0)?
            .rows
            .into_iter()
            .next()
            .map(|pair| {
                if pair.a_id == self.id {
                    (pair.b_id, pair.b_minor, pair.b_currency)
                } else {
                    (pair.a_id, pair.a_minor, pair.a_currency)
                }
            });
        let to_account_id = match &pair {
            Some((other, ..)) => b
                .run(&reads::TXN_BY_ID, &Args::new().text("id", other))
                .map_err(|refused| refused.0)?
                .rows
                .into_iter()
                .next()
                .map(|other| other.account_id),
            None => None,
        };
        let name = match (&pair, txn.title.trim()) {
            (Some(_), "") => words::direction_transfer(EN),
            _ => payee(&txn.title),
        };
        let mut payment = json!({
            "title": name,
            "amount": money_input::magnitude(txn.amount_minor, &txn.currency),
            "flow": money_input::flow(txn.amount_minor),
        });
        if let Some(memo) = txn.memo.as_deref().filter(|memo| !memo.is_empty()) {
            payment["memo"] = json!(memo);
        }
        if let Some((_, minor, currency)) = &pair {
            if *currency != txn.currency {
                payment["to_amount"] = json!(money_input::decimal(*minor, currency));
            }
        } else if let Some(split) = splits.first() {
            payment["category_id"] = json!(split.category_id);
        }
        let rule = if self.weekly { EVERY[0] } else { EVERY[1] };
        self.sheet = Some(
            RepeatSheet::open(Some(rule), &txn.posted_on, &mut b.ui.fields).paying(Payment {
                name,
                amount: fmt_minor(txn.amount_minor, &txn.currency),
                mode: Mode::Auto,
                starts_on: txn.posted_on.clone(),
                from: after(b.door, &txn.posted_on),
            }),
        );
        self.held = Some(Kept {
            account_id: txn.account_id,
            to_account_id,
            day: txn.posted_on,
            payment,
        });
        Ok(())
    }

    fn save(&self, e: &mut Event<'_>, plan: &Plan) -> Outcome {
        let Some(held) = &self.held else {
            return Outcome::pop();
        };
        let mut input = json!({
            "id": mint_uuid_v7(e.door.now_ms()),
            "account_id": held.account_id,
            "term": term(plan, &held.day, &held.payment),
        });
        if let Some(to) = &held.to_account_id {
            input["to_account_id"] = json!(to);
        }
        if !self.loan {
            input["source_id"] = json!(self.id);
        }
        match e.door.act(&Act::new("transaction.add_repeat", input)) {
            Ok(done) => {
                if plan.mode == Mode::Ask {
                    e.door.want_alerts();
                }
                let from = if self.loan {
                    held.day.clone()
                } else {
                    after(e.door, &held.day)
                };
                Outcome {
                    nav: Nav::Pop,
                    ..Outcome::done(&saved_words(e.door, plan, &held.day, &from), done.undo)
                }
            }
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

impl RoomScreen for RepeatFrom {
    fn key(&self) -> String {
        if self.loan {
            return format!("money/account/{}/loan/repeat", self.id);
        }
        format!(
            "money/txn/{}/repeat{}",
            self.id,
            if self.weekly { "/weekly" } else { "" }
        )
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if self.held.is_none()
            && let Err(why) = if self.loan {
                self.load_loan(b)
            } else {
                self.load(b)
            }
        {
            return room(wire::RoomKind::Sheet, &self.key())
                .title(&words::field_repeat(EN))
                .back(&mut b.sel, &shared::kit_dismiss(EN))
                .failed(&mut b.sel, &why, &shared::kit_retry(EN))
                .build();
        }
        let key = self.key();
        match &self.sheet {
            Some(sheet) => sheet.room(b, &key),
            None => room(wire::RoomKind::Sheet, &key)
                .title(&words::field_repeat(EN))
                .build(),
        }
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match RepeatSheet::on(&mut self.sheet, e, tag, input) {
            Some(Heard::Open(outcome)) => *outcome,
            Some(Heard::Payment(plan)) => self.save(e, &plan),
            Some(Heard::Closed | Heard::Rule(..)) => Outcome::pop(),
            None => Outcome::default(),
        }
    }
}

/// One repeating payment: what it is from the next one on, or for the one day it asks about.
#[derive(Default)]
pub(super) struct PaymentForm {
    pub id: String,
    pub day: Option<String>,
    held: Option<Repeat>,
    accounts: String,
    amount: TypedMoney,
    arrives: TypedMoney,
    category_id: String,
    plan: Option<Plan>,
    sheet: Option<RepeatSheet>,
    picking: bool,
    dirty: bool,
}

impl PaymentForm {
    pub(super) fn of(id: &str, day: Option<&str>) -> Self {
        Self {
            id: id.to_owned(),
            day: day.map(str::to_owned),
            ..Self::default()
        }
    }

    fn title(&self) -> String {
        if self.day.is_some() {
            words::due_change(EN)
        } else {
            words::repeat_title(EN)
        }
    }

    fn load(&mut self, b: &mut Build<'_>) -> Result<bool, super::super::door::Refused> {
        let Some(repeat) = b
            .run(&REPEAT_BY_ID, &Args::new().text("id", &self.id))?
            .rows
            .into_iter()
            .next()
        else {
            return Ok(false);
        };
        let accounts = read_all_app_pages(b, &reads::ACCOUNTS)?;
        let named = |id: &str| {
            accounts
                .iter()
                .find(|account| account.id == id)
                .map_or_else(String::new, |account| account.title.clone())
        };
        self.accounts = match &repeat.to_account_id {
            Some(to) => fill(
                &words::accounts_between(EN),
                &[("from", &named(&repeat.account_id)), ("to", &named(to))],
            ),
            None => named(&repeat.account_id),
        };
        let payment = &repeat.term.payment;
        self.amount = TypedMoney::of(payment.amount_minor.saturating_abs(), &repeat.currency);
        if let (Some(minor), Some(currency)) = (payment.to_amount_minor, &repeat.to_currency) {
            self.arrives = TypedMoney::of(minor, currency);
        }
        self.category_id = payment.category_id.clone().unwrap_or_default();
        b.ui.fields.get_or("title", &payment.title);
        b.ui.fields
            .get_or("memo", payment.memo.as_deref().unwrap_or_default());
        self.plan = Some(Plan {
            rule: repeat.term.rrule.clone(),
            mode: repeat.term.mode,
        });
        self.held = Some(repeat);
        Ok(true)
    }

    fn payment(&self, fields: &Fields) -> Option<Value> {
        let held = self.held.as_ref()?;
        let title = fields.value("title").unwrap_or_default().trim().to_owned();
        let minor = self
            .amount
            .minor(&held.currency)
            .filter(|minor| *minor > 0)?;
        if title.is_empty() {
            return None;
        }
        let mut payment = json!({
            "title": title,
            "amount": money_input::decimal(minor, &held.currency),
            "flow": money_input::flow(held.term.payment.amount_minor),
        });
        if held.term.payment.to_amount_minor.is_some() {
            let currency = held.to_currency.as_deref()?;
            let arrives = self.arrives.minor(currency).filter(|minor| *minor > 0)?;
            payment["to_amount"] = json!(money_input::decimal(arrives, currency));
        }
        if !self.category_id.is_empty() {
            payment["category_id"] = json!(self.category_id);
        }
        let memo = fields.value("memo").unwrap_or_default().trim();
        if !memo.is_empty() {
            payment["memo"] = json!(memo);
        }
        Some(payment)
    }

    fn save(&self, e: &mut Event<'_>) -> Outcome {
        let (Some(held), Some(plan), Some(payment)) =
            (&self.held, &self.plan, self.payment(&e.ui.fields))
        else {
            return Outcome::default();
        };
        let (act, sentence) = match &self.day {
            Some(day) => (
                Act::new(
                    "transaction.respond_repeat",
                    json!({
                        "id": held.id,
                        "expected_rev": held.revision,
                        "day": day,
                        "decision": "change",
                        "payment": payment,
                    }),
                ),
                words::due_added(EN),
            ),
            None => (
                Act::new(
                    "transaction.edit_repeat",
                    json!({
                        "id": held.id,
                        "expected_rev": held.revision,
                        "term": term(plan, &held.term.starts_on, &payment),
                    }),
                ),
                words::repeat_edited(EN),
            ),
        };
        match e.door.act(&act) {
            Ok(done) => {
                if plan.mode == Mode::Ask {
                    e.door.want_alerts();
                }
                Outcome {
                    nav: Nav::Pop,
                    ..Outcome::done(&sentence, done.undo)
                }
            }
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }

    fn open_sheet(&mut self, e: &mut Event<'_>) {
        let (Some(held), Some(plan)) = (&self.held, &self.plan) else {
            return;
        };
        let minor = self.amount.minor(&held.currency).unwrap_or_default();
        let income = held.term.payment.amount_minor > 0;
        let title =
            e.ui.fields
                .value("title")
                .unwrap_or_default()
                .trim()
                .to_owned();
        let starts_on = held.term.starts_on.clone();
        self.sheet = Some(
            RepeatSheet::open(Some(&plan.rule), &starts_on, &mut e.ui.fields).paying(Payment {
                name: title,
                amount: fmt_minor(if income { minor } else { -minor }, &held.currency),
                mode: plan.mode,
                from: e.door.shift_day(&e.door.today(), 1).max(starts_on.clone()),
                starts_on,
            }),
        );
    }
}

impl RoomScreen for PaymentForm {
    fn key(&self) -> String {
        match &self.day {
            Some(day) => format!("{DUE}/{}/{day}", self.id),
            None => format!("money/repeat/{}", self.id),
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let key = self.key();
        if let Some(sheet) = &self.sheet {
            return sheet.room(b, &key);
        }
        if self.held.is_none() {
            let why = match self.load(b) {
                Ok(true) => None,
                Ok(false) => Some(words::repeat_gone(EN)),
                Err(refused) => Some(refused.0),
            };
            if let Some(why) = why {
                return room(wire::RoomKind::Editor, &key)
                    .title(&self.title())
                    .failed(&mut b.sel, &why, &shared::kit_retry(EN))
                    .build();
            }
        }
        let Some(held) = self.held.clone() else {
            return room(wire::RoomKind::Editor, &key).build();
        };
        let categories = match read_all_app_pages(b, &reads::CATEGORIES) {
            Ok(rows) => rows,
            Err(refused) => {
                return room(wire::RoomKind::Editor, &key)
                    .title(&self.title())
                    .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                    .build();
            }
        };
        let mut fields = vec![
            self.amount
                .field(
                    &mut b.sel,
                    "amount",
                    &words::field_amount(EN),
                    &held.currency,
                )
                .required()
                .build(),
        ];
        if let (Some(_), Some(currency)) = (held.term.payment.to_amount_minor, &held.to_currency) {
            fields.push(
                self.arrives
                    .field(
                        &mut b.sel,
                        "arrives",
                        &words::transfer_arrives(EN),
                        currency,
                    )
                    .required()
                    .build(),
            );
        }
        fields.push(
            form::text(
                &mut b.sel,
                &mut b.ui.fields,
                "title",
                &words::repeat_field_name(EN),
                wire::RoomTextKind::Line,
                "",
                200,
            )
            .required()
            .build(),
        );
        if held.to_account_id.is_none() {
            fields.push(
                category_field(
                    &mut b.sel,
                    "category",
                    &categories,
                    &self.category_id,
                    &words::no_category_chip(EN),
                )
                .build(),
            );
        }
        fields.push(
            form::text(
                &mut b.sel,
                &mut b.ui.fields,
                "memo",
                &words::field_memo(EN),
                wire::RoomTextKind::Line,
                "",
                2000,
            )
            .hint(&words::field_memo_hint(EN))
            .build(),
        );
        if self.day.is_none() {
            let mut repeat = plan_field(&mut b.sel, self.plan.as_ref(), false);
            repeat.starts_group = true;
            fields.push(repeat);
        }
        let spec = Explicit {
            save_label: &if self.day.is_some() {
                words::due_add(EN)
            } else {
                shared::kit_save(EN)
            },
            save: Handler::Tag("save".to_owned()),
            cancel_label: &shared::kit_cancel(EN),
            cancel: Handler::Back,
            save_enabled: self.payment(&b.ui.fields).is_some(),
            dirty: self.dirty,
            drafted: false,
        };
        let save = Save::Explicit(if self.day.is_some() {
            form::done(&mut b.sel, spec)
        } else {
            form::explicit(&mut b.sel, spec)
        });
        let day = self
            .day
            .as_deref()
            .map(|day| crate::kit::civil::short(EN, day, &b.door.today()));
        let line = match day {
            Some(day) => format!("{} · {day}", self.accounts),
            None => self.accounts.clone(),
        };
        let mut content = vec![
            blocks::quiet(&line),
            form::stacked(form::form(fields, Vec::new(), save)),
        ];
        if self.day.is_none() {
            content.push(blocks::action_stack(vec![blocks::destructive(
                &mut b.sel,
                "repeat/stop",
                &words::repeat_stop(EN),
                "",
                Handler::Tag("stop".to_owned()),
            )]));
            content.push(blocks::footnote(&words::repeat_later(EN)));
        }
        room(wire::RoomKind::Editor, &key)
            .title(&self.title())
            .ready(content)
            .build()
    }

    fn on_answer(&mut self, _: &dyn Door, answer: &str) {
        if std::mem::take(&mut self.picking) {
            answer.clone_into(&mut self.category_id);
            self.dirty = true;
        }
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        if let Some(heard) = RepeatSheet::on(&mut self.sheet, e, tag, input) {
            return match heard {
                Heard::Open(outcome) => *outcome,
                Heard::Payment(plan) => {
                    self.plan = Some(plan);
                    self.dirty = true;
                    Outcome::default()
                }
                Heard::Closed | Heard::Rule(..) => Outcome::default(),
            };
        }
        if let Some(picked) = pick(self.plan.as_ref(), tag, input) {
            match picked {
                Picked::Plan(Some(plan)) => {
                    self.plan = Some(plan);
                    self.dirty = true;
                }
                Picked::Plan(None) => {}
                Picked::Sheet => self.open_sheet(e),
            }
            return Outcome::default();
        }
        let Some(held) = &self.held else {
            return Outcome::default();
        };
        match tag {
            "save" => return self.save(e),
            "stop" => {
                let input = json!({"id": held.id, "expected_rev": held.revision});
                return match e.door.act(&Act::new("transaction.stop_repeat", input)) {
                    Ok(done) => Outcome {
                        nav: Nav::Pop,
                        ..Outcome::done(&words::repeat_stopped(EN), done.undo)
                    },
                    Err(refused) => Outcome::refuse(&refused.0),
                };
            }
            "category" => {
                self.picking = true;
                return Outcome::push(&pick_route(&self.category_id, true));
            }
            "amount" => self.amount.take(input, &held.currency),
            "arrives" => {
                let currency = held.to_currency.clone().unwrap_or_default();
                self.arrives.take(input, &currency);
            }
            "title" | "memo" => {}
            _ => return Outcome::default(),
        }
        self.dirty = true;
        Outcome::default()
    }
}

/// Every unanswered day of the payments that ask, up to today.
fn waiting(b: &mut Build<'_>) -> Result<Vec<(String, RepeatWindow)>, String> {
    b.read(&repeats::REPEAT_DUE.decl);
    let today = b.door.today();
    let from = b.door.shift_day(&today, -DUE_WINDOW);
    let reader = b.reader().map_err(|refused| refused.0)?;
    let mut found = Vec::new();
    let mut cursor = None;
    loop {
        let page = repeat_due(reader, &from, &today, cursor.as_deref())
            .map_err(|_| shared::read_failed(EN))?;
        for window in page.rows {
            found.extend(
                window
                    .days
                    .clone()
                    .into_iter()
                    .map(|day| (day, window.clone())),
            );
        }
        cursor = page.next;
        if cursor.is_none() {
            break;
        }
    }
    found.sort_by(|(a, one), (b, two)| {
        (b, &one.repeat.term.payment.title).cmp(&(a, &two.repeat.term.payment.title))
    });
    Ok(found)
}

pub(in super::super) fn waiting_count(b: &mut Build<'_>) -> Option<u64> {
    waiting(b)
        .ok()
        .and_then(|found| u64::try_from(found.len()).ok())
}

pub(in super::super) fn waiting_row(b: &mut Build<'_>) -> Option<wire::RoomBlock> {
    let count = waiting_count(b).filter(|count| *count > 0)?;
    Some(
        blocks::row(
            &mut b.sel,
            "due/waiting",
            &words::due_waiting(EN, count),
            Handler::Open(DUE.to_owned()),
        )
        .chevron()
        .into_block(),
    )
}

#[derive(Default)]
pub(super) struct DueRoom;

impl DueRoom {
    fn card(b: &mut Build<'_>, day: &str, repeat: &Repeat, account: &str) -> wire::RoomBlock {
        let at = format!("{}/{day}", repeat.id);
        let payment = &repeat.term.payment;
        let answer = |decision: &str| {
            Handler::Act(Act::new(
                "transaction.respond_repeat",
                json!({
                    "id": repeat.id,
                    "expected_rev": repeat.revision,
                    "day": day,
                    "decision": decision,
                }),
            ))
        };
        let row = blocks::still_row(&mut b.sel, &format!("due/{at}"), &payment.title)
            .meta(&format!(
                "{} · {account}",
                crate::kit::civil::short(EN, day, &b.door.today())
            ))
            .amount(
                &fmt_minor(payment.amount_minor, &repeat.currency),
                wire::RoomTone::Neutral,
            )
            .into_block();
        let keys = blocks::action_pills(vec![
            wire::RoomAction {
                primary: true,
                ..blocks::action(
                    &mut b.sel,
                    &format!("due/add/{at}"),
                    &words::due_add(EN),
                    "",
                    answer("add"),
                )
            },
            blocks::action(
                &mut b.sel,
                &format!("due/change/{at}"),
                &words::due_change(EN),
                "",
                Handler::Open(format!("{DUE}/{at}")),
            ),
            blocks::action(
                &mut b.sel,
                &format!("due/skip/{at}"),
                &words::due_skip(EN),
                "",
                answer("skip"),
            ),
        ]);
        blocks::section(&mut b.sel, &format!("section/due/{at}"), "")
            .style(wire::RoomSectionStyle::Card)
            .blocks(vec![row, keys])
            .into_block()
    }

    fn content(b: &mut Build<'_>) -> Result<Vec<wire::RoomBlock>, String> {
        let found = waiting(b)?;
        let accounts = read_all_app_pages(b, &reads::ACCOUNTS).map_err(|refused| refused.0)?;
        let mut content: Vec<wire::RoomBlock> = found
            .iter()
            .map(|(day, window)| {
                let account = accounts
                    .iter()
                    .find(|account| account.id == window.repeat.account_id)
                    .map_or("", |account| account.title.as_str());
                Self::card(b, day, &window.repeat, account)
            })
            .collect();
        if content.is_empty() {
            content.push(blocks::empty(
                blocks::glyph("Repeat", "app.money"),
                &words::due_empty(EN),
                None,
            ));
        }
        Ok(content)
    }
}

impl RoomScreen for DueRoom {
    fn key(&self) -> String {
        DUE.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let content = Self::content(b);
        let page = room(wire::RoomKind::PushedPage, DUE)
            .title(&words::due_title(EN))
            .back(&mut b.sel, &words::title(EN));
        match content {
            Ok(content) => page.ready(content),
            Err(why) => page.failed(&mut b.sel, &why, &shared::kit_retry(EN)),
        }
        .build()
    }
}
