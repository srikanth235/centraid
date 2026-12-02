use jiff::ToSpan;
use jiff::civil::{Date, DateTime};
use serde_json::Value;

pub fn relative(value: &mut Value, today: Date) {
    match value {
        Value::String(text) => {
            if text.starts_with("today")
                && let Some(date) = token(text, today)
            {
                *text = date;
            } else if text.contains("{today") || text.contains("{month") {
                *text = embedded(text, today);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| relative(item, today)),
        Value::Object(fields) => fields.values_mut().for_each(|item| relative(item, today)),
        _ => {}
    }
}

fn embedded(text: &str, today: Date) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = ["{today", "{month"]
        .iter()
        .filter_map(|opener| rest.find(opener))
        .min()
    {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after
            .find('}')
            .and_then(|close| token(&after[..close], today).map(|date| (close, date)))
        {
            Some((close, date)) => {
                out.push_str(&date);
                rest = &after[close + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn token(text: &str, today: Date) -> Option<String> {
    if let Some(rest) = text.strip_prefix("month") {
        let months: i64 = if rest.is_empty() {
            0
        } else {
            rest.parse().ok()?
        };
        let first = today.first_of_month().checked_add(months.months()).ok()?;
        return Some(format!("{:04}-{:02}", first.year(), first.month()));
    }
    let rest = text.strip_prefix("today")?;
    let (rest, time) = match rest.split_once('T') {
        Some((head, time)) => (head, Some(time)),
        None => (rest, None),
    };
    let (rest, year) = match rest.split_once('~') {
        Some((head, year)) => (head, Some(year.parse::<i16>().ok()?)),
        None => (rest, None),
    };
    let days: i64 = if rest.is_empty() {
        0
    } else {
        rest.parse().ok()?
    };
    let mut date = today.checked_add(days.days()).ok()?;
    if let Some(year) = year {
        date = date
            .with()
            .year(year)
            .build()
            .or_else(|_| date.with().year(year).day(28).build())
            .ok()?;
    }
    match time {
        Some(time) if time.len() == 5 && time.as_bytes()[2] == b':' => {
            Some(format!("{date}T{time}"))
        }
        Some(_) => None,
        None => Some(date.to_string()),
    }
}

/// Epoch milliseconds of `YYYY-MM-DD[THH:MM]`, read as UTC; a bare date is 09:00.
pub fn millis_of(text: &str) -> Result<i64, String> {
    let bad = || format!("\"{text}\" is not YYYY-MM-DD[THH:MM]");
    let datetime: DateTime = match text.split_once('T') {
        Some((day, time)) => format!("{day}T{time}:00").parse().map_err(|_| bad())?,
        None => format!("{text}T09:00:00").parse().map_err(|_| bad())?,
    };
    datetime
        .to_zoned(jiff::tz::TimeZone::UTC)
        .map(|zoned| zoned.timestamp().as_millisecond())
        .map_err(|_| bad())
}
