use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{INTEREST, Instalment, Loan, Terms, load};
use crate::commands::entity::with_rev;
use crate::commands::{CommandCtx, money};
use crate::id::{get_id, parse_id_bytes, parse_opt_id_bytes};
use crate::{Result, VaultError};

const RECORDED: &str = "This month’s loan payment is already recorded.";

fn refused(sentence: &str) -> VaultError {
    VaultError::Refused {
        sentence: sentence.to_owned(),
    }
}

fn today(ctx: &CommandCtx<'_, '_>) -> Result<String> {
    let zone: Option<String> = ctx
        .connection()
        .query_row("SELECT zone FROM vault", [], |row| row.get(0))?;
    crate::time::zone::day_in(zone.as_deref(), &ctx.now)
        .ok_or_else(|| refused("Set a time zone for this vault."))
}

fn current(ctx: &CommandCtx<'_, '_>, day: &str) -> Result<Loan> {
    load(ctx.connection(), ctx.required_str("id")?, day)?
        .ok_or_else(|| refused("Choose a loan account that is still here."))
}

pub(in crate::commands) fn payer_check(
    connection: &Connection,
    id: &str,
    currency: &str,
    payer: &str,
) -> Result<Option<String>> {
    let payer_id = parse_id_bytes(payer)?;
    if parse_id_bytes(id)? == payer_id {
        return Ok(Some("Choose another account to pay this loan.".to_owned()));
    }
    let held: Option<String> = connection
        .query_row(
            "SELECT a.currency FROM account a JOIN entity e ON e.id=a.id
              WHERE a.id=?1 AND e.deleted_at IS NULL",
            [payer_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(match held {
        None => Some("Choose a paying account that is still here.".to_owned()),
        Some(code) if code != currency => {
            Some("Choose a paying account in the loan’s currency.".to_owned())
        }
        _ => None,
    })
}

pub(in crate::commands) fn account_change(
    connection: &Connection,
    id: &str,
    currency: &str,
) -> Result<Option<String>> {
    let held = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM account a WHERE a.id=?1 AND a.currency<>?2 AND
          (a.loan_first_minor IS NOT NULL OR EXISTS (SELECT 1 FROM account b WHERE b.loan_paying_id=a.id)))",
        params![parse_id_bytes(id)?, currency],
        |row| row.get::<_, bool>(0),
    )?;
    Ok(held.then(|| {
        "Remove this account from the loan terms before changing its currency.".to_owned()
    }))
}

#[derive(Deserialize)]
struct TermsInput {
    first: String,
    annual_rate_bps: i64,
    payment: String,
    payment_day: i64,
    paying_account_id: String,
}

impl TermsInput {
    fn terms(self, currency: &str) -> Result<Terms> {
        Ok(Terms {
            first_minor: money::parse(&self.first, currency)?,
            annual_rate_bps: self.annual_rate_bps,
            payment_minor: money::parse(&self.payment, currency)?,
            payment_day: self.payment_day,
            paying_account_id: Some(self.paying_account_id),
        })
    }
}

impl Terms {
    #[must_use]
    pub fn input(&self, currency: &str) -> Value {
        json!({
            "first": money::decimal(self.first_minor, currency),
            "annual_rate_bps": self.annual_rate_bps,
            "payment": money::decimal(self.payment_minor, currency),
            "payment_day": self.payment_day,
            "paying_account_id": self.paying_account_id,
        })
    }
}

#[derive(Deserialize)]
struct SetTerms {
    terms: Option<TermsInput>,
    #[serde(default)]
    clear: bool,
}

fn checked_terms(ctx: &CommandCtx<'_, '_>) -> Result<(Loan, Option<Terms>)> {
    let loan = current(ctx, &today(ctx)?)?;
    let input: SetTerms = ctx.parse_input()?;
    if input.clear == input.terms.is_some() {
        return Err(refused("Enter the loan terms or choose to remove them."));
    }
    let terms = input
        .terms
        .map(|value| value.terms(&loan.currency))
        .transpose()?;
    if let Some(terms) = &terms {
        let payer = terms
            .paying_account_id
            .as_deref()
            .ok_or_else(|| refused("Choose a paying account."))?;
        if let Some(reason) = payer_check(ctx.connection(), &loan.id, &loan.currency, payer)? {
            return Err(refused(&reason));
        }
        let basis = loan
            .still_to_pay_minor()
            .filter(|owed| *owed > 0)
            .unwrap_or(terms.first_minor);
        terms.instalment(basis, 0).map_err(refused)?;
    }
    Ok((loan, terms))
}

pub(super) fn set(ctx: &CommandCtx<'_, '_>) -> Result<Value> {
    let (loan, terms) = checked_terms(ctx)?;
    if terms == loan.terms {
        return Ok(json!({"id":loan.id,"changed":false,"rev":loan.revision}));
    }
    let wanted = terms.as_ref();
    let payer = wanted.and_then(|t| t.paying_account_id.as_deref());
    ctx.connection().execute(
        "UPDATE account SET loan_first_minor=?2, loan_rate_bps=?3, loan_payment_minor=?4,
                            loan_payment_day=?5, loan_paying_id=?6 WHERE id=?1",
        params![
            parse_id_bytes(&loan.id)?,
            wanted.map(|t| t.first_minor),
            wanted.map(|t| t.annual_rate_bps),
            wanted.map(|t| t.payment_minor),
            wanted.map(|t| t.payment_day),
            parse_opt_id_bytes(payer)?
        ],
    )?;
    ctx.touch(&loan.id)?;
    with_rev(ctx, &loan.id, json!({"id":loan.id,"changed":true}))
}

#[derive(Deserialize)]
struct Payment {
    posted_on: String,
    expected_owed: String,
    extra: Option<String>,
}

fn available(connection: &Connection, id: &str, month: &str) -> Result<()> {
    if month.len() != 7 || !money::is_day(connection, &format!("{month}-01"))? {
        return Err(refused("Choose a real payment month."));
    }
    if connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM loan_payment p
            JOIN entity line ON line.id IN (p.outflow_id,p.inflow_id,p.interest_id)
           WHERE p.loan_id=?1 AND p.month=?2 AND line.deleted_at IS NULL)",
        params![parse_id_bytes(id)?, month],
        |row| row.get::<_, bool>(0),
    )? {
        return Err(refused(RECORDED));
    }
    Ok(())
}

pub(in crate::commands) struct Posting {
    loan: Loan,
    payer: String,
    category: String,
    day: String,
    month: String,
    instalment: Instalment,
}

fn interest_category(connection: &Connection) -> Result<String> {
    let mut rows = connection.prepare_cached(
        "SELECT id FROM entity INDEXED BY entity_by_title_nocase
          WHERE kind='category' AND title='Interest' COLLATE NOCASE
            AND deleted_at IS NULL AND archived_at IS NULL
          ORDER BY id=?1 DESC LIMIT 2",
    )?;
    let mut found = rows.query([parse_id_bytes(INTEREST)?])?;
    let Some(row) = found.next()? else {
        return Err(refused(
            "Add or unarchive a category named Interest to record this payment.",
        ));
    };
    let id = get_id(row, 0)?;
    if id != INTEREST && found.next()?.is_some() {
        return Err(refused(
            "Keep one active category named Interest so the payment can be filed.",
        ));
    }
    Ok(id)
}

fn checked_payment(ctx: &CommandCtx<'_, '_>) -> Result<Posting> {
    let input: Payment = ctx.parse_input()?;
    let connection = ctx.connection();
    if !money::is_day(connection, &input.posted_on)? {
        return Err(refused("Choose a real payment day."));
    }
    let month = input
        .posted_on
        .get(..7)
        .ok_or_else(|| refused("Choose a real payment day."))?
        .to_owned();
    let loan = current(ctx, &input.posted_on)?;
    available(connection, &loan.id, &month)?;
    let terms = loan
        .terms
        .as_ref()
        .ok_or_else(|| refused("Enter the loan terms first."))?;
    let payer = terms
        .paying_account_id
        .clone()
        .ok_or_else(|| refused("Choose a paying account."))?;
    if let Some(reason) = payer_check(connection, &loan.id, &loan.currency, &payer)? {
        return Err(refused(&reason));
    }
    if loan
        .opening_on
        .as_ref()
        .is_some_and(|day| day >= &input.posted_on)
    {
        return Err(refused(
            "Choose a payment after the loan’s opening balance.",
        ));
    }
    let owed = loan
        .still_to_pay_minor()
        .ok_or_else(|| refused("Enter the loan balance before recording a payment."))?;
    if owed != money::parse(&input.expected_owed, &loan.currency)? {
        return Err(refused(
            "The loan balance has changed, so check the payment again.",
        ));
    }
    let extra = input
        .extra
        .as_deref()
        .map(|raw| money::parse(raw, &loan.currency))
        .transpose()?
        .unwrap_or_default();
    let instalment = terms.instalment(owed, extra).map_err(refused)?;
    Ok(Posting {
        loan,
        payer,
        category: interest_category(connection)?,
        day: input.posted_on,
        month,
        instalment,
    })
}

#[derive(Deserialize)]
struct Lines {
    month: String,
    outflow_id: String,
    inflow_id: String,
    interest_id: String,
}

impl Lines {
    fn record(&self, ctx: &CommandCtx<'_, '_>, loan: &Loan, created: bool) -> Result<Value> {
        ctx.connection().execute(
            "DELETE FROM loan_payment WHERE loan_id=?1 AND month=?2",
            params![parse_id_bytes(&loan.id)?, self.month],
        )?;
        ctx.connection().execute(
            "INSERT INTO loan_payment(loan_id,month,outflow_id,inflow_id,interest_id,created_here)
                VALUES (?1,?2,?3,?4,?5,?6)",
            params![
                parse_id_bytes(&loan.id)?,
                self.month,
                parse_id_bytes(&self.outflow_id)?,
                parse_id_bytes(&self.inflow_id)?,
                parse_id_bytes(&self.interest_id)?,
                created
            ],
        )?;
        Ok(json!({"id":loan.id,"month":self.month,
            "outflow_id":self.outflow_id,"inflow_id":self.inflow_id,"interest_id":self.interest_id,
            "undo":{"id":loan.id,"month":self.month,"expected_rev":loan.revision,"outflow_id":self.outflow_id}}))
    }
}

pub(super) fn pay(ctx: &CommandCtx<'_, '_>) -> Result<Value> {
    let posting = checked_payment(ctx)?;
    let (_, mut result) = posting.write(ctx)?;
    let currency = &posting.loan.currency;
    result["payment"] = json!({
        "amount": money::decimal(posting.instalment.amount_minor, currency),
        "interest": money::decimal(posting.instalment.interest_minor, currency),
        "principal": money::decimal(posting.instalment.principal_minor, currency),
    });
    Ok(result)
}

pub(in crate::commands) enum Repeated {
    Loan(Box<Posting>),
    /// The loan is paid off, or this month's payment is already recorded.
    Nothing,
    /// Not a loan this payment can be split for, so it stays an ordinary transfer.
    Transfer,
}

pub(in crate::commands) fn repeated(
    connection: &Connection,
    loan_id: &str,
    payer: &str,
    day: &str,
    amount_minor: i64,
) -> Result<Repeated> {
    let Some(loan) = load(connection, loan_id, day)? else {
        return Ok(Repeated::Transfer);
    };
    let terms = loan
        .terms
        .clone()
        .filter(|terms| terms.paying_account_id.as_deref() == Some(payer))
        .filter(|_| loan.opening_on.as_deref().is_none_or(|open| open < day));
    let (Some(terms), Some(owed)) = (terms, loan.still_to_pay_minor()) else {
        return Ok(Repeated::Transfer);
    };
    let month = day.get(..7).unwrap_or_default().to_owned();
    match available(connection, &loan.id, &month) {
        Err(VaultError::Refused { .. }) => return Ok(Repeated::Nothing),
        other => other?,
    }
    if owed == 0 {
        return Ok(Repeated::Nothing);
    }
    let paid = Terms {
        payment_minor: amount_minor,
        ..terms
    };
    let (Ok(instalment), Ok(category)) = (paid.instalment(owed, 0), interest_category(connection))
    else {
        return Ok(Repeated::Transfer);
    };
    Ok(Repeated::Loan(Box::new(Posting {
        loan,
        payer: payer.to_owned(),
        category,
        day: day.to_owned(),
        month,
        instalment,
    })))
}

impl Posting {
    pub(in crate::commands) fn transfer(
        &self,
        ctx: &CommandCtx<'_, '_>,
    ) -> Result<(String, String)> {
        let (lines, _) = self.write(ctx)?;
        Ok((lines.outflow_id, lines.inflow_id))
    }

    fn write(&self, ctx: &CommandCtx<'_, '_>) -> Result<(Lines, Value)> {
        let Self {
            loan,
            payer,
            category,
            day,
            month,
            instalment,
        } = self;
        let lines = Lines {
            month: month.clone(),
            outflow_id: ctx.next_id(),
            inflow_id: ctx.next_id(),
            interest_id: ctx.next_id(),
        };
        (ctx.apply)(
            "transaction.transfer",
            json!({
                "id":lines.outflow_id,"other_id":lines.inflow_id,
                "account_id":payer,"to_account_id":loan.id,"posted_on":day,
                "title":loan.title,"amount":money::decimal(instalment.amount_minor, &loan.currency)
            }),
        )?;
        (ctx.apply)(
            "transaction.add",
            json!({
                "id":lines.interest_id,"account_id":loan.id,"posted_on":day,
                "amount":money::decimal(instalment.interest_minor, &loan.currency),"flow":"out","title":"Interest","category_id":category
            }),
        )?;
        let result = lines.record(ctx, loan, true)?;
        Ok((lines, result))
    }
}

fn checked_import(ctx: &CommandCtx<'_, '_>) -> Result<(Loan, Lines)> {
    let loan = current(ctx, &today(ctx)?)?;
    let lines: Lines = ctx.parse_input()?;
    let db = ctx.connection();
    available(db, &loan.id, &lines.month)?;
    let valid = db.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM transfer tr
              JOIN txn o ON o.id=tr.outflow_id JOIN txn i ON i.id=tr.inflow_id
              JOIN txn fee ON fee.id=?3
              JOIN account payer ON payer.id=o.account_id
              JOIN entity eo ON eo.id=o.id JOIN entity ei ON ei.id=i.id JOIN entity ef ON ef.id=fee.id
             WHERE tr.outflow_id=?1 AND tr.inflow_id=?2 AND i.account_id=?4 AND fee.account_id=?4
               AND o.account_id<>?4 AND payer.currency=?5 AND i.amount_minor=-o.amount_minor
               AND fee.amount_minor<=0 AND fee.amount_minor>o.amount_minor
               AND ?6 IN (substr(fee.posted_on,1,7),substr(i.posted_on,1,7),substr(o.posted_on,1,7))
               AND eo.deleted_at IS NULL AND ei.deleted_at IS NULL AND ef.deleted_at IS NULL
               AND NOT EXISTS (SELECT 1 FROM transfer t WHERE t.outflow_id=fee.id OR t.inflow_id=fee.id)
               AND NOT EXISTS (SELECT 1 FROM loan_payment p WHERE p.outflow_id=?1 OR p.inflow_id=?2 OR p.interest_id=?3))",
        params![
            parse_id_bytes(&lines.outflow_id)?,
            parse_id_bytes(&lines.inflow_id)?,
            parse_id_bytes(&lines.interest_id)?,
            parse_id_bytes(&loan.id)?,
            loan.currency,
            lines.month
        ],
        |row| row.get::<_, bool>(0),
    )?;
    if !valid {
        return Err(refused(
            "Import the loan’s transfer and interest lines before linking this payment.",
        ));
    }
    Ok((loan, lines))
}

pub(super) fn import(ctx: &CommandCtx<'_, '_>) -> Result<Value> {
    let (loan, lines) = checked_import(ctx)?;
    lines.record(ctx, &loan, false)
}

#[derive(Deserialize)]
struct Undo {
    id: String,
    month: String,
    outflow_id: String,
}

fn checked_undo(ctx: &CommandCtx<'_, '_>) -> Result<(Undo, Vec<String>)> {
    let undo: Undo = ctx.parse_input()?;
    let held = ctx.connection().query_row(
        "SELECT p.created_here,p.outflow_id,p.inflow_id,p.interest_id,
                EXISTS (SELECT 1 FROM transfer tr WHERE tr.outflow_id=p.outflow_id AND tr.inflow_id=p.inflow_id AND tr.made_together)
                AND (SELECT count(*) FROM txn t JOIN entity e ON e.id=t.id
                      WHERE t.id IN (p.outflow_id,p.inflow_id,p.interest_id)
                      AND t.entered='hand' AND e.deleted_at IS NULL AND e.edit_version=0)=3
           FROM loan_payment p JOIN entity live ON live.id=p.loan_id
          WHERE p.loan_id=?1 AND p.month=?2 AND p.outflow_id=?3 AND live.deleted_at IS NULL",
        params![parse_id_bytes(&undo.id)?, undo.month, parse_id_bytes(&undo.outflow_id)?],
        |row| {
            Ok((
                row.get::<_, bool>(0)?,
                vec![get_id(row, 1)?, get_id(row, 2)?, get_id(row, 3)?],
                row.get::<_, bool>(4)?,
            ))
        },
    ).optional()?;
    match held {
        Some((false, _, _)) => Ok((undo, Vec::new())),
        Some((true, lines, true)) => Ok((undo, lines)),
        _ => Err(refused(
            "This loan payment has changed since it was recorded.",
        )),
    }
}

pub(super) fn undo(ctx: &CommandCtx<'_, '_>) -> Result<Value> {
    let (target, lines) = checked_undo(ctx)?;
    ctx.connection().execute(
        "DELETE FROM loan_payment WHERE loan_id=?1 AND month=?2",
        params![parse_id_bytes(&target.id)?, target.month],
    )?;
    if !lines.is_empty() {
        (ctx.apply)("entity.trash", json!({"ids":lines}))?;
    }
    Ok(json!({"id":target.id,"trashed":lines}))
}

pub(super) fn check(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let checked = match ctx.command {
        "account.set_loan" => checked_terms(ctx).map(drop),
        "transaction.pay_loan" => checked_payment(ctx).map(drop),
        "transaction.import_loan_payment" => checked_import(ctx).map(drop),
        _ => checked_undo(ctx).map(drop),
    };
    match checked {
        Ok(()) => Ok(None),
        Err(VaultError::Refused { sentence }) => Ok(Some(sentence)),
        Err(VaultError::InvalidInput { .. }) => Ok(Some(
            "Check the loan details and the paying account.".to_owned(),
        )),
        Err(error) => Err(error),
    }
}
