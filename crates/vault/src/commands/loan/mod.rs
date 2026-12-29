use rusqlite::{Connection, OptionalExtension, Row, named_params};

use crate::Result;
use crate::id::{get_id_by_name, get_opt_id_by_name, parse_id_bytes};

mod actions;
mod projection;
mod registry;

pub(super) use actions::{Repeated, account_change, payer_check, repeated};
pub use registry::definitions;

pub use projection::{Instalment, Payoff, Projection, Terms};

pub const INTEREST: &str = "category:fees.interest";

macro_rules! status_columns {
    () => {
        "
    SELECT a.id, owner.title, owner.edit_version, a.currency, a.opening_minor, a.opening_on,
           a.loan_first_minor, a.loan_rate_bps, a.loan_payment_minor, a.loan_payment_day, a.loan_paying_id,
           payer.title AS payer_title, bank.currency AS payer_currency, :day AS as_of,
           (SELECT sum(t.amount_minor) FROM txn t INDEXED BY txn_by_account_day
               CROSS JOIN entity line ON line.id=t.id
              WHERE t.account_id=a.id
                AND t.posted_on>CASE WHEN a.opening_on>:day THEN :day ELSE coalesce(a.opening_on,'') END
                AND t.posted_on<=CASE WHEN a.opening_on>:day THEN a.opening_on ELSE :day END
                AND t.status='posted' AND line.deleted_at IS NULL) AS net_minor,
           (SELECT max(p.month) FROM loan_payment p
               CROSS JOIN txn credit ON credit.id=p.inflow_id
               CROSS JOIN entity line ON line.id=credit.id
              WHERE p.loan_id=a.id AND p.month<=substr(:day,1,7)
                AND credit.posted_on<=:day AND credit.status='posted'
                AND line.deleted_at IS NULL) AS paid_through"
    };
}

macro_rules! payer {
    () => {
        "
      LEFT JOIN entity payer ON payer.id=a.loan_paying_id AND payer.deleted_at IS NULL
      LEFT JOIN account bank ON bank.id=payer.id"
    };
}

pub const STATUS: &str = concat!(
    status_columns!(),
    "
      FROM account a
      CROSS JOIN entity owner ON owner.id=a.id",
    payer!(),
    "
     WHERE a.id=:id AND a.type='loan' AND owner.deleted_at IS NULL"
);

pub const LIST: &str = concat!(
    status_columns!(),
    "
      FROM entity owner INDEXED BY entity_by_title
      CROSS JOIN account a ON a.id=owner.id",
    payer!(),
    "
     WHERE owner.kind='account' AND a.type='loan' AND owner.deleted_at IS NULL
       AND owner.archived_at IS NULL AND (owner.title,owner.id)>(:after_title,:after_id)
     ORDER BY owner.title,owner.id LIMIT :n"
);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loan {
    pub id: String,
    pub title: String,
    pub currency: String,
    pub revision: i64,
    pub balance_minor: Option<i64>,
    pub as_of: String,
    pub opening_on: Option<String>,
    pub paid_through: Option<String>,
    pub terms: Option<Terms>,
    pub payer_title: Option<String>,
    pub payer_currency: Option<String>,
}

impl Loan {
    pub fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        let as_of: String = row.get("as_of")?;
        let opening_on: Option<String> = row.get("opening_on")?;
        let opening: i64 = row.get("opening_minor")?;
        let net: Option<i64> = row.get("net_minor")?;
        let balance_minor = match opening_on.as_deref() {
            Some(opened) if opened > as_of.as_str() => opening.checked_sub(net.unwrap_or_default()),
            None if net.is_none() => None,
            _ => opening.checked_add(net.unwrap_or_default()),
        };
        Ok(Self {
            id: get_id_by_name(row, "id")?,
            title: row.get("title")?,
            currency: row.get("currency")?,
            revision: row.get("edit_version")?,
            balance_minor,
            as_of,
            opening_on,
            paid_through: row.get("paid_through")?,
            terms: terms_of(row)?,
            payer_title: row.get("payer_title")?,
            payer_currency: row.get("payer_currency")?,
        })
    }

    #[must_use]
    pub fn still_to_pay_minor(&self) -> Option<i64> {
        self.balance_minor?.min(0).checked_neg()
    }

    pub fn project(
        &self,
        extra_minor: i64,
    ) -> std::result::Result<Option<Projection>, &'static str> {
        let (Some(terms), Some(owed)) = (&self.terms, self.still_to_pay_minor()) else {
            return Ok(None);
        };
        terms
            .project(
                owed,
                &self.as_of,
                self.paid_through.as_deref(),
                self.opening_on.as_deref(),
                extra_minor,
            )
            .map(Some)
    }
}

pub(super) fn terms_of(row: &Row<'_>) -> rusqlite::Result<Option<Terms>> {
    let Some(first_minor) = row.get::<_, Option<i64>>("loan_first_minor")? else {
        return Ok(None);
    };
    Ok(Some(Terms {
        first_minor,
        annual_rate_bps: row.get("loan_rate_bps")?,
        payment_minor: row.get("loan_payment_minor")?,
        payment_day: row.get("loan_payment_day")?,
        paying_account_id: get_opt_id_by_name(row, "loan_paying_id")?,
    }))
}

fn load(connection: &Connection, id: &str, day: &str) -> Result<Option<Loan>> {
    let id = parse_id_bytes(id)?;
    Ok(connection
        .prepare_cached(STATUS)?
        .query_row(named_params! {":id":id,":day":day}, Loan::of)
        .optional()?)
}
