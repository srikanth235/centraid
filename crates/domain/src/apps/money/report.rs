use crate::read::Args;
use centraid_vault::time::zone::parse_wall_iso;

mod queries;
mod spent;

pub use queries::{CATEGORY, LARGEST, OVERVIEW, SPENT};
pub use spent::{
    BUCKETS, Days, Largest, Spending, SpentRow, args as spent_args, spending as spending_of,
};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ReportError {
    #[error("Choose 1, 3, 6 or 12 months.")]
    Months,
    #[error("Choose one currency.")]
    Currency,
    #[error("Choose a valid day for the report.")]
    Day,
    #[error("The report amount is too large to show.")]
    Overflow,
}

#[derive(Debug, Clone)]
pub struct Window {
    currency: String,
    today: String,
    this_month: i64,
    months: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Month {
    pub month: String,
    pub unfinished: bool,
    pub total_minor: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub currency: String,
    pub from_day: String,
    pub to_day: String,
    pub months: Vec<Month>,
    pub total_minor: Option<i64>,
    pub previous_minor: Option<i64>,
    pub change_minor: Option<i64>,
    pub change_bp: Option<i64>,
    pub full_month_average_minor: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Overview {
    pub summary: Summary,
    pub categories: Vec<Category>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Category {
    pub category_id: Option<String>,
    pub title: Option<String>,
    pub total_minor: i64,
    pub share_bp: Option<u32>,
    pub change_minor: Option<i64>,
    pub payment_count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CategoryReport {
    pub summary: Summary,
    pub payment_count: i64,
    pub payees: Vec<Payee>,
    pub largest: Vec<Payment>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Payee {
    pub title: String,
    pub total_minor: i64,
    pub payment_count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Payment {
    pub id: String,
    pub posted_on: String,
    pub payee: String,
    pub amount_minor: i64,
}

type Monthly = [Option<i64>; 24];

#[derive(Debug)]
pub struct CategoryRow {
    category_id: Option<String>,
    title: Option<String>,
    payments: i64,
    amounts: Monthly,
}

#[derive(Debug)]
pub enum DetailRow {
    Payee {
        title: String,
        payments: i64,
        amounts: Box<Monthly>,
    },
    Payment(Payment),
}

impl Window {
    pub fn new(today: &str, months: usize, currency: &str) -> Result<Self, ReportError> {
        if !matches!(months, 1 | 3 | 6 | 12) {
            return Err(ReportError::Months);
        }
        if currency.len() != 3 || !currency.bytes().all(|b| b.is_ascii_uppercase()) {
            return Err(ReportError::Currency);
        }
        let day = parse_wall_iso(today)
            .filter(|_| today.len() == 10)
            .ok_or(ReportError::Day)?;
        let this_month = day.year * 12 + day.month - 1;
        if this_month + 1 < (2 * months) as i64 {
            return Err(ReportError::Day);
        }
        Ok(Self {
            currency: currency.to_owned(),
            today: today.to_owned(),
            this_month,
            months,
        })
    }

    fn month(&self, offset: usize) -> String {
        let month = self.this_month - offset as i64;
        format!("{:04}-{:02}", month / 12, month % 12 + 1)
    }

    fn start(&self, months: usize) -> String {
        format!("{}-01", self.month(months - 1))
    }

    #[must_use]
    pub fn args(&self) -> Args {
        Args::new()
            .text("currency", &self.currency)
            .day("from_day", self.start(2 * self.months))
            .day("start_day", self.start(self.months))
            .day("to_day", &self.today)
    }

    #[must_use]
    pub fn category_args(&self, category_id: Option<&str>) -> Args {
        self.args()
            .text("category", category_id.unwrap_or_default())
    }

    pub fn overview(
        &self,
        rows: impl IntoIterator<Item = CategoryRow>,
    ) -> Result<Overview, ReportError> {
        let mut totals = [None; 24];
        let mut categories = Vec::new();
        for row in rows {
            let spent = spending(row.amounts)?;
            combine(&mut totals, &spent)?;
            let Some(total_minor) = total(&spent[..self.months])? else {
                continue;
            };
            let previous = total(&spent[self.months..2 * self.months])?;
            categories.push(Category {
                category_id: row.category_id,
                title: row.title,
                total_minor,
                change_minor: previous.map(|before| total_minor - before),
                share_bp: None,
                payment_count: row.payments,
            });
        }
        let summary = self.summary(totals)?;
        if let Some(total) = summary.total_minor.filter(|total| *total > 0) {
            for category in &mut categories {
                category.share_bp = u32::try_from(ratio(category.total_minor, total)).ok();
            }
        }
        categories.sort_by(|a, b| {
            b.total_minor
                .cmp(&a.total_minor)
                .then_with(|| a.title.cmp(&b.title))
                .then_with(|| a.category_id.cmp(&b.category_id))
        });
        Ok(Overview {
            summary,
            categories,
        })
    }

    pub fn category(
        &self,
        rows: impl IntoIterator<Item = DetailRow>,
    ) -> Result<CategoryReport, ReportError> {
        let mut totals = [None; 24];
        let mut payees = Vec::new();
        let mut largest = Vec::new();
        let mut payment_count = 0_i64;
        for row in rows {
            match row {
                DetailRow::Payee {
                    title,
                    payments,
                    amounts,
                } => {
                    combine(&mut totals, &amounts)?;
                    payment_count = payment_count
                        .checked_add(payments)
                        .ok_or(ReportError::Overflow)?;
                    if payments > 0
                        && let Some(total_minor) = total(&spending(*amounts)?[..self.months])?
                    {
                        payees.push(Payee {
                            title,
                            total_minor,
                            payment_count: payments,
                        });
                    }
                }
                DetailRow::Payment(mut payment) => {
                    payment.amount_minor = payment
                        .amount_minor
                        .checked_neg()
                        .ok_or(ReportError::Overflow)?;
                    largest.push(payment);
                }
            }
        }
        payees.sort_by(|a, b| {
            b.total_minor
                .cmp(&a.total_minor)
                .then_with(|| a.title.cmp(&b.title))
        });
        Ok(CategoryReport {
            summary: self.summary(spending(totals)?)?,
            payment_count,
            payees,
            largest,
        })
    }

    fn summary(&self, totals: Monthly) -> Result<Summary, ReportError> {
        let months = (0..self.months)
            .rev()
            .map(|offset| Month {
                month: self.month(offset),
                unfinished: offset == 0,
                total_minor: totals[offset],
            })
            .collect();
        let total_minor = total(&totals[..self.months])?;
        let previous_minor = total(&totals[self.months..2 * self.months])?;
        let change_minor = total_minor
            .zip(previous_minor)
            .map(|(now, before)| now - before);
        let change_bp = change_minor
            .zip(previous_minor)
            .filter(|(_, before)| *before != 0)
            .and_then(|(change, before)| i64::try_from(ratio(change, before)).ok());
        let full = &totals[1..self.months];
        let observed = full.iter().flatten().count() as i64;
        let full_month_average_minor =
            total(full)?.map(|sum| sum / observed + i64::from(sum % observed * 2 >= observed));
        Ok(Summary {
            currency: self.currency.clone(),
            from_day: self.start(self.months),
            to_day: self.today.clone(),
            months,
            total_minor,
            previous_minor,
            change_minor,
            change_bp,
            full_month_average_minor,
        })
    }
}

fn spending(mut amounts: Monthly) -> Result<Monthly, ReportError> {
    for value in &mut amounts {
        *value = match *value {
            Some(net) if net <= 0 => Some(net.checked_neg().ok_or(ReportError::Overflow)?),
            _ => None,
        };
    }
    Ok(amounts)
}

fn combine(totals: &mut Monthly, amounts: &Monthly) -> Result<(), ReportError> {
    for (total, amount) in totals.iter_mut().zip(amounts) {
        if let Some(amount) = amount {
            *total = Some(
                total
                    .unwrap_or(0)
                    .checked_add(*amount)
                    .ok_or(ReportError::Overflow)?,
            );
        }
    }
    Ok(())
}

fn total(months: &[Option<i64>]) -> Result<Option<i64>, ReportError> {
    let mut amounts = months.iter().flatten();
    let Some(first) = amounts.next() else {
        return Ok(None);
    };
    amounts
        .try_fold(*first, |sum, amount| sum.checked_add(*amount))
        .map(Some)
        .ok_or(ReportError::Overflow)
}

fn ratio(value: i64, total: i64) -> i128 {
    (i128::from(value) * 10_000 + i128::from(value.signum()) * i128::from(total) / 2)
        / i128::from(total)
}
