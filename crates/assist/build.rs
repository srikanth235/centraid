const PROTOCOL_SPEC: &str = "centraid-assist/v2|dialect:sql-select+not+isnull+clashes+eval+do+clarify|temporal:closed-v4|mentions:typed-matches+canonical-prev|escape:zwsp-v2";

fn main() {
    let hash = blake3::hash(PROTOCOL_SPEC.as_bytes()).to_hex();
    println!("cargo:rustc-env=CENTRAID_ASSIST_PROTOCOL={hash}");
}
