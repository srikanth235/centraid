use crate::civil::shift_day;
use crate::read::Args;

/// The most bars one view of spending has.
pub const BUCKETS: usize = 13;

const EDGES: [&str; BUCKETS + 1] = [
    "d0", "d1", "d2", "d3", "d4", "d5", "d6", "d7", "d8", "d9", "d10", "d11", "d12", "d13",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpentRow {
    pub category_id: Option<String>,
    pub title: Option<String>,
    pub several: bool,
    pub amounts: [Option<i64>; BUCKETS],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Largest {
    pub id: String,
    pub title: String,
    pub posted_on: String,
    pub amount_minor: i64,
    pub payments: i64,
}

/// A run of days, both ends included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Days {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Spending {
    pub total_minor: i64,
    /// What each run of days adds to the total; `None` when nothing moved in it.
    pub bars: Vec<Option<i64>>,
    /// The category with the most spending in more than one payment: its id, its name and what it adds.
    pub top: Option<(String, String, i64)>,
}

/// The arguments of [`super::SPENT`] for `bars`, which follow one another without a gap.
#[must_use]
pub fn args(bars: &[Days], currency: &str, title: &str) -> Option<Args> {
    let (first, last) = (bars.first()?, bars.last()?);
    if bars.len() > BUCKETS {
        return None;
    }
    let after = shift_day(&last.to, 1)?;
    let args = Args::new()
        .text("currency", currency)
        .text("title", title.to_lowercase())
        .day("from_day", &first.from)
        .day("to_day", &last.to);
    Some(EDGES.iter().enumerate().fold(args, |args, (at, name)| {
        let day = match bars.get(at) {
            Some(bar) => bar.from.as_str(),
            None if at == bars.len() => after.as_str(),
            None => "",
        };
        args.text(name, day)
    }))
}

/// The report's own rule: a category's money within one calendar month is netted, and it counts as
/// spending only when it did not come out ahead.
#[must_use]
pub fn spending(
    rows: impl IntoIterator<Item = SpentRow>,
    bars: &[Days],
    only: Option<&str>,
) -> Spending {
    let mut out = Spending {
        bars: vec![None; bars.len()],
        ..Spending::default()
    };
    for row in rows {
        if only.is_some() && row.category_id.as_deref() != only {
            continue;
        }
        let mut adds = 0_i64;
        let mut start = 0;
        while start < bars.len() {
            let month = bars[start].from.get(..7);
            let end = (start..bars.len())
                .find(|at| bars[*at].from.get(..7) != month)
                .unwrap_or(bars.len());
            let net = row.amounts[start..end]
                .iter()
                .flatten()
                .fold(0_i64, |sum, amount| sum.saturating_add(*amount));
            if net < 0 {
                adds = adds.saturating_sub(net);
                for at in start..end {
                    if let Some(amount) = row.amounts[at] {
                        let bar = out.bars[at].get_or_insert(0);
                        *bar = bar.saturating_sub(amount);
                    }
                }
            }
            start = end;
        }
        out.total_minor = out.total_minor.saturating_add(adds);
        if let (Some(id), Some(title)) = (row.category_id, row.title)
            && adds > 0
            && row.several
            && out.top.as_ref().is_none_or(|(_, _, most)| adds > *most)
        {
            out.top = Some((id, title, adds));
        }
    }
    out
}
