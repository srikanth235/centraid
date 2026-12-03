/// The ISO 4217 minor-unit exponent for the codes a member plausibly holds; an unlisted code is 2.
pub fn minor_units(code: &str) -> u8 {
    match code {
        "BIF" | "CLP" | "DJF" | "GNF" | "ISK" | "JPY" | "KMF" | "KRW" | "PYG" | "RWF" | "UGX"
        | "UYI" | "VND" | "VUV" | "XAF" | "XOF" | "XPF" => 0,
        "BHD" | "IQD" | "JOD" | "KWD" | "LYD" | "OMR" | "TND" => 3,
        "CLF" | "UYW" => 4,
        _ => 2,
    }
}

pub fn search_forms(minor: i64, currency: &str) -> String {
    let exp = minor_units(currency);
    let divisor = 10_u64.pow(u32::from(exp));
    let absolute = minor.unsigned_abs();
    let amount = if exp == 0 {
        absolute.to_string()
    } else {
        format!(
            "{}.{:0width$}",
            absolute / divisor,
            absolute % divisor,
            width = usize::from(exp)
        )
    };
    format!("\n{absolute} {amount} {} {currency}", absolute / divisor)
}
