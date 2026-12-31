use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::loan::{self, Repeated};
use super::{CommandCtx, money};
use crate::id::{get_id, get_opt_id, parse_id_bytes, parse_opt_id_bytes};
use crate::time::{
    recurrence::{self, ExpandInput, Semantics},
    rrule::{self, Freq, Until},
    zone,
};
use crate::{Result, VaultError};

mod automatic;
mod currency;
mod portable;
mod registry;
mod snooze;

pub use automatic::catch_up_batch;
pub(super) use currency::{currency_check, relabel};
pub(crate) use portable::export;
pub use registry::definitions;
pub(super) use snooze::{is_repeat, snooze, snooze_refusal};

fn refused(sentence: &str) -> VaultError {
    VaultError::Refused {
        sentence: sentence.to_owned(),
    }
}

const STALE: &str = "Open this repeat again to see what changed.";
const GONE: &str = "This repeat is no longer available.";
const LOAN_PAID: &str =
    "This month’s loan payment is already recorded, or the loan has nothing left to pay.";
const INVALID_DAY: &str = "Choose a day this payment repeats on.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Payment {
    pub title: String,
    pub amount_minor: i64,
    pub to_amount_minor: Option<i64>,
    pub category_id: Option<String>,
    pub memo: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Auto,
    Ask,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Term {
    pub starts_on: String,
    pub rrule: String,
    pub mode: Mode,
    pub payment: Payment,
}

#[derive(Deserialize)]
struct PaymentInput {
    title: String,
    amount: String,
    flow: money::Flow,
    to_amount: Option<String>,
    category_id: Option<String>,
    memo: Option<String>,
}

impl PaymentInput {
    fn payment(self, connection: &Connection, accounts: &Accounts) -> Result<Payment> {
        let currency = money::account_currency(connection, &accounts.account_id)?;
        let to_amount_minor = match self.to_amount {
            Some(raw) => {
                let id = accounts
                    .to_account_id
                    .as_deref()
                    .ok_or_else(|| refused("Choose the account receiving the transfer."))?;
                Some(money::parse(
                    &raw,
                    &money::account_currency(connection, id)?,
                )?)
            }
            None => None,
        };
        Ok(Payment {
            title: self.title,
            amount_minor: self.flow.amount(&self.amount, &currency)?,
            to_amount_minor,
            category_id: self.category_id,
            memo: self.memo,
        })
    }
}

#[derive(Deserialize)]
struct TermInput {
    starts_on: String,
    rrule: String,
    mode: Mode,
    payment: PaymentInput,
}

impl TermInput {
    fn term(self, connection: &Connection, accounts: &Accounts) -> Result<Term> {
        let mut term = Term {
            starts_on: self.starts_on,
            rrule: self.rrule,
            mode: self.mode,
            payment: self.payment.payment(connection, accounts)?,
        };
        term.validate(connection, accounts)?;
        Ok(term)
    }
}

impl Term {
    #[must_use]
    pub fn input(&self, currency: &str, to_currency: Option<&str>) -> Value {
        json!({
            "starts_on": self.starts_on,
            "rrule": self.rrule,
            "mode": self.mode,
            "payment": self.payment.input(currency, to_currency),
        })
    }

    pub fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            starts_on: row.get("starts_on")?,
            rrule: row.get("rrule")?,
            mode: match row.get::<_, String>("mode")?.as_str() {
                "auto" => Mode::Auto,
                "ask" => Mode::Ask,
                _ => return Err(rusqlite::Error::InvalidQuery),
            },
            payment: Payment {
                title: row.get("title")?,
                amount_minor: row.get("amount_minor")?,
                to_amount_minor: row.get("to_amount_minor")?,
                category_id: crate::id::get_opt_id_by_name(row, "category_id")?,
                memo: row.get("memo")?,
            },
        })
    }

    fn validate(&mut self, connection: &Connection, accounts: &Accounts) -> Result<()> {
        if !money::is_day(connection, &self.starts_on)? || self.starts_on.starts_with("0000") {
            return Err(refused("Choose a real date for the first payment."));
        }
        let rule = rrule::assert_supported(&self.rrule)
            .map_err(|_| refused("Choose a valid repeat and end date."))?;
        if rule.interval > 9999
            || rule.count.is_some_and(|n| n > 100_000)
            || matches!(rule.until_bound(), Some(Until::Floating(_) | Until::Utc(_)))
        {
            return Err(refused(
                "Choose a repeat that ends on a date or after a number of payments.",
            ));
        }
        self.rrule = rule.to_canonical();
        if self.rrule.len() > 512
            || payment_days(
                &self.rrule,
                &self.starts_on,
                &self.starts_on,
                "9999-12-31",
                1,
            )
            .is_empty()
        {
            return Err(refused("Choose a repeat with at least one payment."));
        }
        self.payment.validate(connection, accounts)
    }

    fn insert(&self, connection: &Connection, id: &str, rev: i64, effective: &str) -> Result<()> {
        connection.execute(
            "INSERT INTO money_repeat_term
              (repeat_id, revision, effective_on, starts_on, rrule, mode, title, memo,
               amount_minor, to_amount_minor, category_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                parse_id_bytes(id)?,
                rev,
                effective,
                self.starts_on,
                self.rrule,
                match self.mode {
                    Mode::Ask => "ask",
                    Mode::Auto => "auto",
                },
                self.payment.title,
                self.payment.memo,
                self.payment.amount_minor,
                self.payment.to_amount_minor,
                parse_opt_id_bytes(self.payment.category_id.as_deref())?
            ],
        )?;
        Ok(())
    }
}

#[must_use]
pub fn payment_days(
    rrule: &str,
    start: &str,
    from: &str,
    through: &str,
    limit: usize,
) -> Vec<String> {
    let (Some(mut rule), Some(anchor)) = (rrule::parse(rrule), zone::parse_wall_iso(start)) else {
        return Vec::new();
    };
    if limit == 0 || from > through || rule.interval > 9999 {
        return Vec::new();
    }
    if matches!(rule.freq, Freq::Monthly | Freq::Yearly)
        && rule.by_day.is_empty()
        && rule.by_week_no.is_empty()
        && rule.by_year_day.is_empty()
        && rule.by_set_pos.is_empty()
        && rule.by_month_day.len() <= 1
    {
        let day = rule.by_month_day.first().copied().unwrap_or(anchor.day);
        if day >= 29 && (rule.freq == Freq::Monthly || rule.by_month.len() <= 1) {
            if rule.freq == Freq::Yearly && rule.by_month.is_empty() {
                rule.by_month.push(anchor.month);
            }
            rule.by_month_day = vec![day, -1];
            rule.by_set_pos = vec![1];
        }
    }
    recurrence::expand(
        &ExpandInput::new(
            &rule.to_canonical(),
            start,
            from,
            &format!("{through}T23:59:59"),
        )
        .with_semantics(Semantics::AllDay)
        .at_most(limit),
    )
    .into_iter()
    .map(|instance| instance.start)
    .collect()
}

fn today(connection: &Connection, now: &str) -> Result<String> {
    let zone: Option<String> = connection
        .query_row("SELECT zone FROM vault", [], |row| row.get(0))
        .optional()?
        .flatten();
    zone::day_in(zone.as_deref(), now).ok_or_else(|| refused("Choose a time zone for this vault."))
}

fn tomorrow(ctx: &CommandCtx<'_, '_>) -> Result<String> {
    let today = today(ctx.connection(), &ctx.now)?;
    ctx.connection()
        .query_row("SELECT date(?1, '+1 day')", [today], |r| r.get(0))
        .map_err(Into::into)
}

#[derive(Deserialize, Serialize)]
struct Accounts {
    id: String,
    account_id: String,
    to_account_id: Option<String>,
    source_id: Option<String>,
}

impl Accounts {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: get_id(row, 0)?,
            account_id: get_id(row, 1)?,
            to_account_id: get_opt_id(row, 2)?,
            source_id: get_opt_id(row, 3)?,
        })
    }

    fn validate_new(&self, connection: &Connection) -> Result<()> {
        let id = parse_id_bytes(&self.id)?;
        if !crate::model::is_minted_id(&self.id)
            || !money::is_free(connection, &self.id)?
            || connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM money_repeat WHERE id=?1)",
                [id],
                |row| row.get::<_, bool>(0),
            )?
        {
            return Err(refused("Choose a new repeat."));
        }
        if !money::is_live(connection, &self.account_id, crate::model::Kind::Account)? {
            return Err(refused("Choose an account that is still here."));
        }
        if let Some(to) = &self.to_account_id
            && (parse_id_bytes(to)? == parse_id_bytes(&self.account_id)?
                || !money::is_live(connection, to, crate::model::Kind::Account)?)
        {
            return Err(refused("Choose a different account for the transfer."));
        }
        if let Some(source) = &self.source_id
            && !connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM txn t JOIN entity e ON e.id=t.id
                  WHERE t.id=?1 AND t.account_id=?2 AND e.deleted_at IS NULL)",
                params![parse_id_bytes(source)?, parse_id_bytes(&self.account_id)?],
                |row| row.get::<_, bool>(0),
            )?
        {
            return Err(refused("Choose a payment from this account."));
        }
        Ok(())
    }

    fn insert(&self, ctx: &CommandCtx<'_, '_>, rev: i64, stopped_on: Option<&str>) -> Result<()> {
        ctx.connection().execute(
            "INSERT INTO money_repeat(id, account_id, to_account_id, source_id, revision, stopped_on)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![parse_id_bytes(&self.id)?, parse_id_bytes(&self.account_id)?,
                parse_opt_id_bytes(self.to_account_id.as_deref())?, parse_opt_id_bytes(self.source_id.as_deref())?,
                rev, stopped_on],
        )?;
        ctx.mark_for_index(&self.account_id);
        Ok(())
    }
}

impl Payment {
    #[must_use]
    pub fn input(&self, currency: &str, to_currency: Option<&str>) -> Value {
        let to_amount = match self.to_amount_minor {
            Some(amount) => {
                let Some(code) = to_currency else {
                    return Value::Null;
                };
                Some(money::decimal(amount, code))
            }
            None => None,
        };
        json!({
            "title": self.title,
            "amount": money::magnitude(self.amount_minor, currency),
            "flow": money::flow(self.amount_minor),
            "to_amount": to_amount,
            "category_id": self.category_id,
            "memo": self.memo,
        })
    }

    fn validate(&mut self, connection: &Connection, accounts: &Accounts) -> Result<()> {
        self.title = money::squash(&self.title);
        if self.title.is_empty() || self.title.chars().count() > 200 {
            return Err(refused("Give the payment a name of up to 200 characters."));
        }
        if self
            .memo
            .as_ref()
            .is_some_and(|value| value.chars().count() > 2000)
        {
            return Err(refused("Keep the note to 2,000 characters."));
        }
        if self.amount_minor == 0 || self.amount_minor == i64::MIN {
            return Err(refused("Enter a nonzero payment amount."));
        }
        if let Some(destination) = &accounts.to_account_id {
            if self.amount_minor > 0 || self.category_id.is_some() {
                return Err(refused(
                    "Enter a transfer as money leaving the first account with no category.",
                ));
            }
            let same: bool = connection.query_row(
                "SELECT a.currency = b.currency FROM account a JOIN account b ON b.id=?2 WHERE a.id=?1",
                params![parse_id_bytes(&accounts.account_id)?, parse_id_bytes(destination)?],
                |row| row.get(0),
            )?;
            if same {
                if self
                    .to_amount_minor
                    .is_some_and(|value| value != -self.amount_minor)
                {
                    return Err(refused("Enter the same amount for both accounts."));
                }
                self.to_amount_minor = None;
            } else if self.to_amount_minor.is_none_or(|value| value <= 0) {
                return Err(refused("Enter the amount received in the other currency."));
            }
        } else if self.to_amount_minor.is_some() {
            return Err(refused("Choose the account receiving the transfer."));
        }
        if let Some(category) = &self.category_id
            && let Some(sentence) = money::fileable(connection, category)?
        {
            return Err(refused(&sentence));
        }
        Ok(())
    }

    fn write(
        &self,
        ctx: &CommandCtx<'_, '_>,
        accounts: &Accounts,
        day: &str,
    ) -> Result<Option<(String, Option<String>)>> {
        if let Some(to) = &accounts.to_account_id {
            let (from, paid) = (&accounts.account_id, -self.amount_minor);
            match loan::repeated(ctx.connection(), to, from, day, paid)? {
                Repeated::Loan(posting) => {
                    let (outflow, inflow) = posting.transfer(ctx)?;
                    return Ok(Some((outflow, Some(inflow))));
                }
                Repeated::Nothing => return Ok(None),
                Repeated::Transfer => {}
            }
        }
        let id = ctx.next_id();
        let currency = money::account_currency(ctx.connection(), &accounts.account_id)?;
        let mut input = json!({"id": id, "account_id": accounts.account_id, "posted_on": day,
            "title": self.title, "amount": money::magnitude(self.amount_minor, &currency)});
        if let Some(memo) = &self.memo {
            input["memo"] = json!(memo);
        }
        if let Some(to) = &accounts.to_account_id {
            let other = ctx.next_id();
            input["to_account_id"] = json!(to);
            input["other_id"] = json!(other);
            if let Some(amount) = self.to_amount_minor {
                let code = money::account_currency(ctx.connection(), to)?;
                input["to_amount"] = json!(money::decimal(amount, &code));
            }
            (ctx.apply)("transaction.transfer", input)?;
            Ok(Some((id, Some(other))))
        } else {
            input["flow"] = json!(money::flow(self.amount_minor));
            if let Some(category) = &self.category_id {
                input["category_id"] = json!(category);
            }
            (ctx.apply)("transaction.add", input)?;
            Ok(Some((id, None)))
        }
    }
}

#[derive(Deserialize)]
struct Target {
    id: String,
    expected_rev: i64,
}

struct Held {
    accounts: Accounts,
    rev: i64,
    stopped_on: Option<String>,
}

impl Held {
    fn load(ctx: &CommandCtx<'_, '_>) -> Result<Self> {
        let input: Target = ctx.parse_input()?;
        let held = ctx
            .connection()
            .query_row(
                "SELECT r.id, r.account_id, r.to_account_id, r.source_id, r.revision, r.stopped_on
               FROM money_repeat r JOIN entity e ON e.id=r.account_id
               LEFT JOIN entity dest ON dest.id=r.to_account_id
              WHERE r.id=?1 AND e.deleted_at IS NULL AND dest.deleted_at IS NULL",
                [parse_id_bytes(&input.id)?],
                |row| {
                    Ok(Self {
                        accounts: Accounts::of(row)?,
                        rev: row.get(4)?,
                        stopped_on: row.get(5)?,
                    })
                },
            )
            .optional()?
            .ok_or_else(|| refused(GONE))?;
        if input.expected_rev != held.rev {
            return Err(refused(STALE));
        }
        Ok(held)
    }

    fn advance(&self, ctx: &CommandCtx<'_, '_>, stopped: Option<&str>) -> Result<Value> {
        let id = &self.accounts.id;
        let rev = self.rev.checked_add(1).ok_or_else(|| refused(STALE))?;
        ctx.connection().execute(
            "UPDATE money_repeat SET revision=?2, stopped_on=?3 WHERE id=?1",
            params![parse_id_bytes(id)?, rev, stopped],
        )?;
        ctx.mark_for_index(&self.accounts.account_id);
        Ok(receipt(id, rev))
    }
}

fn receipt(id: &str, rev: i64) -> Value {
    json!({"id":id, "revision":rev, "undo":{"id":id,"expected_rev":rev}})
}

#[derive(Deserialize)]
struct NewRepeat<T> {
    #[serde(flatten)]
    accounts: Accounts,
    term: T,
}

fn new_repeat(ctx: &CommandCtx<'_, '_>) -> Result<NewRepeat<Term>> {
    let NewRepeat { accounts, term }: NewRepeat<TermInput> = ctx.parse_input()?;
    let connection = ctx.connection();
    accounts.validate_new(connection)?;
    let term = term.term(connection, &accounts)?;
    Ok(NewRepeat { accounts, term })
}

fn add(ctx: &CommandCtx<'_, '_>) -> Result<Value> {
    let NewRepeat { accounts, term } = new_repeat(ctx)?;
    let connection = ctx.connection();
    let today = today(connection, &ctx.now)?;
    let from: String = connection.query_row(
        "SELECT coalesce((SELECT max(date(posted_on, '+1 day'), ?2) FROM txn WHERE id=?1), min(?2, ?3))",
        params![
            parse_opt_id_bytes(accounts.source_id.as_deref())?,
            today,
            term.starts_on
        ],
        |row| row.get(0),
    )?;
    accounts.insert(ctx, 1, None)?;
    let id = &accounts.id;
    term.insert(connection, id, 1, &from)?;
    let mut result = receipt(id, 1);
    if term.mode == Mode::Auto {
        automatic::post(ctx, &accounts, 1, &mut result)?;
    }
    Ok(result)
}

#[derive(Deserialize)]
struct Edit {
    term: TermInput,
}

fn edited(ctx: &CommandCtx<'_, '_>) -> Result<(Held, Term, String)> {
    let held = Held::load(ctx)?;
    if held.stopped_on.is_some() {
        return Err(refused("This payment has stopped repeating."));
    }
    let Edit { term } = ctx.parse_input()?;
    let term = term.term(ctx.connection(), &held.accounts)?;
    let effective = tomorrow(ctx)?;
    if payment_days(&term.rrule, &term.starts_on, &effective, "9999-12-31", 1).is_empty() {
        return Err(refused("Choose a repeat with a payment still to come."));
    }
    Ok((held, term, effective))
}

fn edit(ctx: &CommandCtx<'_, '_>) -> Result<Value> {
    let (held, term, effective) = edited(ctx)?;
    term.insert(
        ctx.connection(),
        &held.accounts.id,
        held.rev + 1,
        &effective,
    )?;
    held.advance(ctx, None)
}

fn stop(ctx: &CommandCtx<'_, '_>) -> Result<Value> {
    Held::load(ctx)?.advance(ctx, Some(&tomorrow(ctx)?))
}

#[derive(Debug, Deserialize, Serialize)]
struct Decision {
    day: String,
    decision: String,
    txn_id: Option<String>,
    other_id: Option<String>,
}

impl Decision {
    fn insert(&self, connection: &Connection, id: &str, rev: i64) -> Result<()> {
        connection.execute(
            "INSERT INTO money_repeat_day(repeat_id, day, revision, decision, txn_id, other_id)
             VALUES (?1, ?2, ?3, nullif(?4,'skip'), ?5, ?6)",
            params![
                parse_id_bytes(id)?,
                self.day,
                rev,
                self.decision,
                parse_opt_id_bytes(self.txn_id.as_deref())?,
                parse_opt_id_bytes(self.other_id.as_deref())?
            ],
        )?;
        Ok(())
    }

    fn record(
        ctx: &CommandCtx<'_, '_>,
        accounts: &Accounts,
        rev: i64,
        day: &str,
        decision: &str,
        payment: Option<&Payment>,
    ) -> Result<Self> {
        let written = match payment {
            Some(payment) => payment.write(ctx, accounts, day)?,
            None => None,
        };
        let decision = if written.is_some() { decision } else { "skip" };
        let (txn_id, other_id) = written.map_or((None, None), |(id, other)| (Some(id), other));
        let result = Self {
            day: day.to_owned(),
            decision: decision.to_owned(),
            txn_id,
            other_id,
        };
        result.insert(ctx.connection(), &accounts.id, rev)?;
        Ok(result)
    }
}

#[derive(Deserialize)]
struct Response<T> {
    day: String,
    decision: String,
    payment: Option<T>,
}

fn response(ctx: &CommandCtx<'_, '_>) -> Result<(Held, Response<Payment>)> {
    let held = Held::load(ctx)?;
    let Response {
        day,
        decision,
        payment,
    }: Response<PaymentInput> = ctx.parse_input()?;
    let connection = ctx.connection();
    let id = parse_id_bytes(&held.accounts.id)?;
    if !money::is_day(connection, &day)?
        || held.stopped_on.as_ref().is_some_and(|stop| &day >= stop)
    {
        return Err(refused(INVALID_DAY));
    }
    let term = connection
        .query_row(
            "SELECT * FROM money_repeat_term WHERE repeat_id=?1 AND effective_on<=?2
         ORDER BY effective_on DESC, revision DESC LIMIT 1",
            params![id, day],
            Term::of,
        )
        .optional()?
        .ok_or_else(|| refused(INVALID_DAY))?;
    if payment_days(&term.rrule, &term.starts_on, &day, &day, 1).is_empty() {
        return Err(refused(INVALID_DAY));
    }
    if connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM money_repeat_day WHERE repeat_id=?1 AND day=?2)",
        params![id, day],
        |row| row.get::<_, bool>(0),
    )? {
        return Err(refused("This payment has already been handled."));
    }
    if decision != "skip" && (term.mode != Mode::Ask || day > today(connection, &ctx.now)?) {
        return Err(refused("Choose a payment that is due for your review."));
    }
    if (decision == "change") != payment.is_some() {
        return Err(refused("Give the changed payment its details."));
    }
    let mut payment = payment
        .map(|value| value.payment(connection, &held.accounts))
        .transpose()?;
    if let Some(value) = payment.as_mut() {
        value.validate(connection, &held.accounts)?;
    }
    if decision == "add" {
        payment = Some(term.payment);
    }
    if let (Some(value), Some(to)) = (&payment, &held.accounts.to_account_id) {
        let (from, paid) = (&held.accounts.account_id, -value.amount_minor);
        if matches!(
            loan::repeated(connection, to, from, &day, paid)?,
            Repeated::Nothing
        ) {
            return Err(refused(LOAN_PAID));
        }
    }
    Ok((
        held,
        Response {
            day,
            decision,
            payment,
        },
    ))
}

fn respond(ctx: &CommandCtx<'_, '_>) -> Result<Value> {
    let (
        held,
        Response {
            day,
            decision,
            payment,
        },
    ) = response(ctx)?;
    let recorded = Decision::record(
        ctx,
        &held.accounts,
        held.rev + 1,
        &day,
        &decision,
        payment.as_ref(),
    )?;
    let mut result = held.advance(ctx, held.stopped_on.as_deref())?;
    result["day"] = json!(recorded);
    Ok(result)
}

fn undo(ctx: &CommandCtx<'_, '_>) -> Result<(Held, Vec<String>, usize, bool)> {
    let held = Held::load(ctx)?;
    let connection = ctx.connection();
    let id = parse_id_bytes(&held.accounts.id)?;
    let rev = held.rev;
    let mut stmt = connection.prepare_cached(
        "SELECT d.txn_id, d.other_id, coalesce(d.decision, 'skip'), e.edit_version, t.entered,
                dest.edit_version, other.entered, e.deleted_at, dest.deleted_at,
                fee.id, fee.edit_version, fee.deleted_at
           FROM money_repeat_day d
           LEFT JOIN loan_payment p ON p.outflow_id=d.txn_id LEFT JOIN entity fee ON fee.id=p.interest_id
           LEFT JOIN entity e ON e.id=d.txn_id LEFT JOIN txn t ON t.id=d.txn_id
           LEFT JOIN entity dest ON dest.id=d.other_id LEFT JOIN txn other ON other.id=d.other_id
          WHERE d.repeat_id=?1 AND d.revision=?2",
    )?;
    let mut rows = stmt.query(params![id, rev])?;
    let mut trash = Vec::new();
    let mut count = 0;
    let mut automatic = false;
    while let Some(row) = rows.next()? {
        count += 1;
        let decision: String = row.get(2)?;
        if decision == "skip" {
            continue;
        }
        automatic = decision == "auto";
        let hand = row.get::<_, Option<String>>(4)?.as_deref() == Some("hand")
            && row.get::<_, Option<i64>>(3)? == Some(0)
            && row.get::<_, Option<i64>>(7)?.is_none();
        let other = row.get::<_, Option<String>>(6)?.as_deref() == Some("hand")
            && row.get::<_, Option<i64>>(5)? == Some(0)
            && row.get::<_, Option<i64>>(8)?.is_none();
        let interest = get_opt_id(row, 9)?;
        let kept = interest.is_none()
            || (row.get::<_, Option<i64>>(10)? == Some(0)
                && row.get::<_, Option<i64>>(11)?.is_none());
        if !hand || !kept || (held.accounts.to_account_id.is_some() && !other) {
            return Err(refused("A payment has changed since it was added."));
        }
        trash.push(get_id(row, 0)?);
        if other {
            trash.push(get_id(row, 1)?);
        }
        trash.extend(interest);
    }
    if rev != 1
        && count == 0
        && held.stopped_on.is_none()
        && !connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM money_repeat_term WHERE repeat_id=?1 AND revision=?2)",
            params![id, rev],
            |row| row.get::<_, bool>(0),
        )?
    {
        return Err(refused(STALE));
    }
    Ok((held, trash, count, automatic))
}

fn restore(ctx: &CommandCtx<'_, '_>) -> Result<Value> {
    let (held, trash, count, automatic) = undo(ctx)?;
    let connection = ctx.connection();
    let id = parse_id_bytes(&held.accounts.id)?;
    let rev = held.rev;
    if !trash.is_empty() {
        connection.execute(
            "DELETE FROM loan_payment WHERE outflow_id IN
               (SELECT txn_id FROM money_repeat_day WHERE repeat_id=?1 AND revision=?2)",
            params![id, rev],
        )?;
        (ctx.apply)("entity.trash", json!({"ids":trash}))?;
    }
    ctx.mark_for_index(&held.accounts.account_id);
    if rev == 1 {
        connection.execute("DELETE FROM money_repeat WHERE id=?1", [id])?;
        return Ok(json!({"id":held.accounts.id, "trashed":trash}));
    }
    let mut stopped = held.stopped_on.as_deref();
    if count > 0 {
        if automatic {
            connection.execute(
                "UPDATE money_repeat_day SET decision=NULL, txn_id=NULL, other_id=NULL
               WHERE repeat_id=?1 AND revision=?2",
                params![id, rev],
            )?;
        } else {
            connection.execute(
                "DELETE FROM money_repeat_day WHERE repeat_id=?1 AND revision=?2",
                params![id, rev],
            )?;
        }
    } else if connection.execute(
        "DELETE FROM money_repeat_term WHERE repeat_id=?1 AND revision=?2",
        params![id, rev],
    )? == 0
    {
        if stopped.is_none() {
            return Err(refused(STALE));
        }
        stopped = None;
    }
    held.advance(ctx, stopped)?;
    Ok(json!({"id":held.accounts.id, "revision":rev+1, "trashed":trash}))
}

fn check(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let checked = match ctx.command {
        "transaction.add_repeat" => new_repeat(ctx).map(drop),
        "transaction.edit_repeat" => edited(ctx).map(drop),
        "transaction.respond_repeat" => response(ctx).map(drop),
        "transaction.restore_repeat" => undo(ctx).map(drop),
        "transaction.import_repeat" => portable::check(ctx),
        _ => Held::load(ctx).and_then(|held| {
            if ctx.command == "transaction.stop_repeat" && held.stopped_on.is_some() {
                Err(refused("This payment has already stopped repeating."))
            } else {
                Ok(())
            }
        }),
    };
    match checked {
        Ok(()) => Ok(None),
        Err(VaultError::Refused { sentence }) => Ok(Some(sentence)),
        Err(VaultError::InvalidInput { .. }) => {
            Ok(Some("Check the details of this repeating payment.".into()))
        }
        Err(error) => Err(error),
    }
}
