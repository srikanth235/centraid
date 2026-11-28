//! Small Gregorian date helpers for the historical statement reader.

#[must_use]
pub fn format(year: i32, month: u32, day: u32) -> String {
    format!("{year:04}-{month:02}-{day:02}")
}

#[must_use]
pub fn is_valid(year: i32, month: u32, day: u32) -> bool {
    crate::time::recurrence::parse_instant_ms(&format!(
        "{}T00:00:00.000Z",
        format(year, month, day)
    ))
    .is_some()
}
