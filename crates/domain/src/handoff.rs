//! Where another app on the phone is asked to go: a map, or a call.

/// What a map is asked for: the place in words, or its coordinates. A link is not a place.
#[must_use]
pub fn destination(location: Option<&str>, coordinates: Option<(f64, f64)>) -> Option<String> {
    match location.map(str::trim) {
        Some(text) if text.is_empty() || text.contains("://") => None,
        Some(text) => Some(text.to_owned()),
        None => {
            let (lat, lon) = coordinates?;
            (lat.abs() <= 90.0 && lon.abs() <= 180.0).then(|| format!("{lat},{lon}"))
        }
    }
}

#[must_use]
pub fn directions_url(platform: &str, destination: &str) -> Option<String> {
    let base = match platform {
        "ios" => "https://maps.apple.com/?daddr=",
        "android" => "https://www.google.com/maps/dir/?api=1&destination=",
        _ => return None,
    };
    Some(format!("{base}{}", percent_encode(destination)))
}

#[must_use]
pub fn dialled(number: &str) -> Option<String> {
    let digits = number
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '+')
        .collect::<String>();
    (!digits.is_empty()).then_some(digits)
}

#[must_use]
pub fn percent_encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}
