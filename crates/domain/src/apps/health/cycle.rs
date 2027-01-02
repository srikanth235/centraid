use crate::apps::id;
use crate::civil::shift_day;
use crate::read::{DEFAULT_PAGE, ParamTy, Read, ReadDecl, Shape, desc, param, read};
use centraid_vault::commands::health_log::column;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub rev: i64,
    pub day: String,
    pub bleeding: String,
    pub feelings: Vec<String>,
    pub note: Option<String>,
}

pub const DAYS: Read<Entry> = read(
    ReadDecl {
        name: "health.cycle_days",
        shape: Shape::PagedList,
        sql: "SELECT c.id,e.edit_version,c.day,c.bleeding,c.feelings,c.note
             FROM cycle_day c CROSS JOIN entity e ON e.id=c.id
             WHERE c.day BETWEEN :from_day AND :to_day AND c.day<:a AND e.deleted_at IS NULL
               AND (:query='' OR instr(lower(coalesce(c.note,'')),lower(:query))>0
                   OR instr(c.feelings,lower(:query))>0 OR c.bleeding=lower(:query))
             ORDER BY c.day DESC LIMIT :n",
        params: &[
            param("from_day", ParamTy::Day),
            param("to_day", ParamTy::Day),
            param("query", ParamTy::Text),
        ],
        reads: &["cycle_day"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[desc("day", "a")],
    },
    |row| {
        Ok(Entry {
            id: id(row, "id")?,
            rev: row.get("edit_version")?,
            day: row.get("day")?,
            bleeding: row.get("bleeding")?,
            feelings: column(row, "feelings")?,
            note: row.get("note")?,
        })
    },
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Period {
    pub first: String,
    pub last: String,
}

pub const PERIODS: Read<Period> = read(
    ReadDecl {
        name: "health.periods",
        shape: Shape::PagedList,
        sql: "SELECT c.day AS first,
               (SELECT d.day FROM cycle_day d INDEXED BY cycle_bleeding CROSS JOIN entity v ON v.id=d.id
                WHERE d.bleeding<>'none' AND d.ordinal>=c.ordinal AND d.day<=:today AND v.deleted_at IS NULL
                AND NOT EXISTS(SELECT 1 FROM cycle_day b INDEXED BY cycle_bleeding JOIN entity f ON f.id=b.id
                   WHERE b.bleeding<>'none' AND b.ordinal=d.ordinal+1 AND b.day<=:today AND f.deleted_at IS NULL)
                ORDER BY d.ordinal LIMIT 1) AS last
             FROM cycle_day c INDEXED BY period_days CROSS JOIN entity e ON e.id=c.id
             WHERE c.bleeding<>'none' AND c.day<=:today AND c.day<:a AND e.deleted_at IS NULL
               AND NOT EXISTS(SELECT 1 FROM cycle_day p INDEXED BY cycle_bleeding JOIN entity t ON t.id=p.id
                 WHERE p.bleeding<>'none' AND p.ordinal=c.ordinal-1 AND t.deleted_at IS NULL)
             ORDER BY c.day DESC LIMIT :n",
        params: &[param("today",ParamTy::Day)],
        reads: &["cycle_day"],
        across: &["entity"],
        bound: 7,
        cursor: &[desc("first","a")],
    },
    |row| {
        Ok(Period {
            first: row.get("first")?,
            last: row.get("last")?,
        })
    },
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Estimate {
    pub whole_cycles: usize,
    pub usual_days: i64,
    pub earliest: String,
    pub latest: String,
}

fn days_between(first: &str, last: &str) -> Option<i64> {
    use centraid_vault::time::zone::{parse_wall_iso, wall_epoch};
    Some((wall_epoch(parse_wall_iso(last)?) - wall_epoch(parse_wall_iso(first)?)) / 86_400_000)
}

pub fn day_number(periods: &[Period], today: &str) -> Option<i64> {
    let elapsed = days_between(&periods.first()?.first, today)?;
    (elapsed >= 0).then_some(elapsed + 1)
}

pub fn estimate(periods: &[Period], today: &str) -> Option<Estimate> {
    let mut days = Vec::new();
    let mut starts = periods
        .iter()
        .filter(|p| p.first.as_str() <= today)
        .map(|p| p.first.as_str());
    let recent = starts.next()?;
    let mut end = recent;
    for start in starts.take(6) {
        let length = days_between(start, end)?;
        if length <= 0 {
            return None;
        }
        days.push(length);
        end = start;
    }
    if days.len() < 2 {
        return None;
    }
    let count = days.len() as i64;
    let mean = (days.iter().sum::<i64>() + count / 2) / count;
    let min = *days.iter().min()?;
    let max = *days.iter().max()?;
    let (first, last) = if max - min > 3 {
        (min, max)
    } else {
        (mean, mean)
    };
    Some(Estimate {
        whole_cycles: days.len(),
        usual_days: mean,
        earliest: shift_day(recent, first)?,
        latest: shift_day(recent, last)?,
    })
}
