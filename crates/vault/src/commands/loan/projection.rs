use serde::{Deserialize, Serialize};

use crate::time::zone::{add_wall_days, parse_wall_iso, wall_iso};

pub const TOO_SMALL: &str =
    "Choose a payment larger than the monthly interest so the loan balance goes down.";
const OUT_OF_RANGE: &str = "These payments extend beyond the dates this loan can show.";
const TOO_LARGE: &str = "This payment is too large to record.";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Terms {
    pub first_minor: i64,
    pub annual_rate_bps: i64,
    pub payment_minor: i64,
    pub payment_day: i64,
    pub paying_account_id: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Instalment {
    pub amount_minor: i64,
    pub interest_minor: i64,
    pub principal_minor: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Payoff {
    pub next_on: String,
    pub next: Instalment,
    pub last_on: String,
    pub last_payment_minor: i64,
    pub months: i64,
    pub interest_minor: i128,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Projection {
    pub still_to_pay_minor: i64,
    pub paid_minor: i64,
    pub scheduled: Option<Payoff>,
    pub with_extra: Option<Payoff>,
    pub months_saved: Option<i64>,
    pub interest_saved_minor: Option<i128>,
}

impl Terms {
    pub(super) fn validate(&self) -> Result<(), &'static str> {
        if self.first_minor <= 0 {
            return Err("Enter the original loan amount as a positive number.");
        }
        if self.annual_rate_bps < 0 {
            return Err("Enter a yearly rate of zero or more.");
        }
        if self.payment_minor <= 0 {
            return Err("Enter a positive monthly payment.");
        }
        if !(1..=31).contains(&self.payment_day) {
            return Err("Choose a payment day from 1 to 31.");
        }
        Ok(())
    }

    pub fn instalment(&self, owed: i64, extra_minor: i64) -> Result<Instalment, &'static str> {
        self.validate()?;
        if owed <= 0 {
            return Err("This loan has nothing left to pay.");
        }
        if extra_minor < 0 {
            return Err("Enter extra payments as a positive amount.");
        }
        let interest = (i128::from(owed) * i128::from(self.annual_rate_bps) + 60_000) / 120_000;
        let payment = self
            .payment_minor
            .checked_add(extra_minor)
            .ok_or(TOO_LARGE)?;
        if i128::from(payment) <= interest {
            return Err(TOO_SMALL);
        }
        let interest_minor = i64::try_from(interest).map_err(|_| TOO_LARGE)?;
        let principal_minor = owed.min(payment - interest_minor);
        Ok(Instalment {
            amount_minor: principal_minor + interest_minor,
            interest_minor,
            principal_minor,
        })
    }

    fn due_on(&self, month: i64) -> Result<String, &'static str> {
        let year = month.div_euclid(12);
        if !(1..=9999).contains(&year) {
            return Err(OUT_OF_RANGE);
        }
        let number = month.rem_euclid(12) + 1;
        let first = parse_wall_iso(&format!("{year:04}-{number:02}-01")).ok_or(OUT_OF_RANGE)?;
        let after = add_wall_days(first, 31);
        let last = add_wall_days(after, -after.day);
        Ok(wall_iso(
            add_wall_days(first, self.payment_day.min(last.day) - 1),
            false,
        ))
    }

    fn payoff(&self, mut owed: i64, start: i64, extra_minor: i64) -> Result<Payoff, &'static str> {
        let next = self.instalment(owed, extra_minor)?;
        let next_on = self.due_on(start)?;
        let mut interest_minor = 0_i128;
        for month in start..120_000 {
            let instalment = self.instalment(owed, extra_minor)?;
            interest_minor += i128::from(instalment.interest_minor);
            owed -= instalment.principal_minor;
            if owed == 0 {
                return Ok(Payoff {
                    next_on,
                    next,
                    last_on: self.due_on(month)?,
                    last_payment_minor: instalment.amount_minor,
                    months: month - start + 1,
                    interest_minor,
                });
            }
        }
        Err(OUT_OF_RANGE)
    }

    pub fn project(
        &self,
        owed: i64,
        today: &str,
        paid_through: Option<&str>,
        opening_on: Option<&str>,
        extra_minor: i64,
    ) -> Result<Projection, &'static str> {
        self.validate()?;
        if owed < 0 {
            return Err("Check the balance of this loan.");
        }
        if extra_minor < 0 {
            return Err("Enter extra payments as a positive amount.");
        }
        let mut projection = Projection {
            still_to_pay_minor: owed,
            paid_minor: (self.first_minor - owed).max(0),
            scheduled: None,
            with_extra: None,
            months_saved: None,
            interest_saved_minor: None,
        };
        if owed == 0 {
            return Ok(projection);
        }
        let civil = parse_wall_iso(today).ok_or(OUT_OF_RANGE)?;
        let mut start = civil.year * 12 + civil.month - 1;
        let date = self.due_on(start)?;
        if date.as_str() < today || opening_on.is_some_and(|opened| date.as_str() <= opened) {
            start += 1;
        }
        if let Some(paid) = paid_through {
            let posted = parse_wall_iso(&format!("{paid}-01")).ok_or(OUT_OF_RANGE)?;
            start = start.max(posted.year * 12 + posted.month);
        }
        let scheduled = self.payoff(owed, start, 0)?;
        if extra_minor > 0 {
            let faster = self.payoff(owed, start, extra_minor)?;
            projection.months_saved = Some(scheduled.months - faster.months);
            projection.interest_saved_minor =
                Some(scheduled.interest_minor - faster.interest_minor);
            projection.with_extra = Some(faster);
        }
        projection.scheduled = Some(scheduled);
        Ok(projection)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn car() -> Terms {
        Terms {
            first_minor: 120_000_000,
            annual_rate_bps: 850,
            payment_minor: 1_720_000,
            payment_day: 5,
            paying_account_id: None,
        }
    }

    #[test]
    fn loan_months_and_interest_follow_the_payments_in_minor_units() {
        let plan = car()
            .project(84_000_000, "2026-11-24", None, None, 500_000)
            .unwrap();
        assert_eq!(plan.paid_minor, 36_000_000);
        let scheduled = plan.scheduled.unwrap();
        assert_eq!(scheduled.next_on, "2026-12-05");
        assert_eq!(scheduled.next.interest_minor, 595_000);
        assert_eq!(scheduled.next.principal_minor, 1_125_000);
        assert_eq!(scheduled.months, 61);
        assert_eq!(scheduled.last_on, "2031-12-05");
        assert_eq!(scheduled.last_payment_minor, 254_047);
        assert_eq!(scheduled.interest_minor, 19_454_047);
        assert_eq!(plan.with_extra.unwrap().last_on, "2030-08-05");
        assert_eq!(plan.months_saved, Some(16));
        assert_eq!(plan.interest_saved_minor, Some(5_322_587));
    }

    #[test]
    fn short_months_recover_and_a_zero_rate_ends_on_a_smaller_payment() {
        let loan = Terms {
            annual_rate_bps: 0,
            payment_minor: 400,
            payment_day: 31,
            ..car()
        };
        let future = loan
            .project(550, "2028-01-02", Some("2028-01"), None, 0)
            .unwrap();
        let normal = future.scheduled.unwrap();
        assert_eq!(normal.next_on, "2028-02-29");
        assert_eq!(normal.last_on, "2028-03-31");
        assert_eq!(normal.last_payment_minor, 150);
        assert_eq!(normal.interest_minor, 0);
        assert_eq!(future.months_saved, None);
        assert!(
            loan.project(0, "2028-01-01", None, None, 0)
                .unwrap()
                .scheduled
                .is_none()
        );
        assert!(loan.project(1, "2028-01-01", None, None, -1).is_err());
    }

    #[test]
    fn interest_rounds_half_up_and_a_payment_must_reduce_the_balance() {
        let loan = Terms {
            annual_rate_bps: 1200,
            payment_minor: 1,
            ..car()
        };
        assert_eq!(loan.instalment(50, 0), Err(TOO_SMALL));
        assert_eq!(loan.instalment(49, 0).unwrap().interest_minor, 0);
        assert_eq!(loan.instalment(50, 1).unwrap().interest_minor, 1);
        assert_eq!(car().instalment(i64::MAX, 0), Err(TOO_SMALL));
        assert_eq!(car().instalment(10, i64::MAX), Err(TOO_LARGE));
    }
}
