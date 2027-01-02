//! THE BROWSERS TAKEN AT THEIR WORD for the page that is open: any other app that names a page is asking
//! for that page's logins, so it is taken as itself. From the list Google keeps of the apps that may ask
//! for a passkey for any site (<https://www.gstatic.com/gpm-passkeys-privileged-apps/apps.json>, read
//! 2026-12-30): the released browsers in it that people use.

const CHROME: &str = "F0:FD:6C:5B:41:0F:25:CB:25:C3:B5:33:46:C8:97:2F:AE:30:F8:EE:74:11:DF:91:04:80:AD:6B:2D:60:DB:83";
const CHROME_EARLY: &str = "3D:7A:12:23:01:9A:A3:9D:9E:A0:E3:43:6A:B7:C0:89:6B:FB:4F:B6:79:F4:DE:5F:E7:C2:3F:32:6C:8F:99:4A";
const CHROMIUM: &str = "C6:AD:B8:B8:3C:6D:4C:17:D2:92:AF:DE:56:FD:48:8A:51:D3:16:FF:8F:2C:11:C5:41:02:23:BF:F8:A7:DB:B3";
const FIREFOX: &str = "A7:8B:62:A5:16:5B:44:94:B2:FE:AD:9E:76:A2:80:D2:2D:93:7F:EE:62:51:AE:CE:59:94:46:B2:EA:31:9B:04";
const FIREFOX_FOCUS: &str = "62:03:A4:73:BE:36:D6:4E:E3:7F:87:FA:50:0E:DB:C7:9E:AB:93:06:10:AB:9B:9F:A4:CA:7D:5C:1F:1B:4F:FC";
const EDGE: &str = "01:E1:99:97:10:A8:2C:27:49:B4:D5:0C:44:5D:C8:5D:67:0B:61:36:08:9D:0A:76:6A:73:82:7C:82:A1:EA:C9";
const BRAVE: &str = "9C:2D:B7:05:13:51:5F:DB:FB:BC:58:5B:3E:DF:3D:71:23:D4:DC:67:C9:4F:FD:30:63:61:C1:D7:9B:BF:18:AC";
const SAMSUNG: &str = "34:DF:0E:7A:9F:1C:F1:89:2E:45:C0:56:B4:97:3C:D8:1C:CF:14:8A:40:50:D1:1A:EA:4A:C5:A6:5F:90:0A:42";
const OPERA: &str = "5D:6A:FB:F8:7F:65:2A:F0:46:47:AD:A0:DF:63:4C:F2:23:70:90:0B:16:4B:09:D5:0B:D2:3A:A2:CB:52:85:B8";
const VIVALDI: &str = "E8:A7:85:44:65:5B:A8:C0:98:17:F7:32:76:8F:56:89:B1:66:2E:C4:B2:BC:5A:0B:C0:EC:13:8D:33:CA:3D:1E";
const DUCKDUCKGO: &str = "BB:7B:B3:1C:57:3C:46:A1:DA:7F:C5:C5:28:A6:AC:F4:32:10:84:56:FE:EC:50:81:0C:7F:33:69:4E:B3:D2:D4";

const BROWSERS: [(&str, &[&str]); 25] = [
    ("com.android.chrome", &[CHROME]),
    (
        "com.chrome.beta",
        &[
            "DA:63:3D:34:B6:9E:63:AE:21:03:B4:9D:53:CE:05:2F:C5:F7:F3:C5:3A:AB:94:FD:C2:A2:08:BD:FD:14:24:9C",
            CHROME_EARLY,
        ],
    ),
    (
        "com.chrome.dev",
        &[
            "90:44:EE:5F:EE:4B:BC:5E:21:DD:44:66:54:31:C4:EB:1F:1F:71:A3:27:16:A0:BC:92:7B:CB:B3:92:33:CA:BF",
            CHROME_EARLY,
        ],
    ),
    (
        "com.chrome.canary",
        &[
            "20:19:DF:A1:FB:23:EF:BF:70:C5:BC:D1:44:3C:5B:EA:B0:4F:3F:2F:F4:36:6E:9A:C1:E3:45:76:39:A2:4C:FC",
        ],
    ),
    ("org.chromium.chrome", &[CHROMIUM]),
    ("app.vanadium.browser", &[CHROMIUM]),
    ("org.mozilla.firefox", &[FIREFOX]),
    ("org.mozilla.firefox_beta", &[FIREFOX]),
    (
        "org.mozilla.fenix",
        &[
            "50:04:77:90:88:E7:F9:88:D5:BC:5C:C5:F8:79:8F:EB:F4:F8:CD:08:4A:1B:2A:46:EF:D4:C8:EE:4A:EA:F2:11",
        ],
    ),
    ("org.mozilla.focus", &[FIREFOX_FOCUS]),
    ("org.mozilla.klar", &[FIREFOX_FOCUS]),
    ("com.microsoft.emmx", &[EDGE]),
    ("com.microsoft.emmx.beta", &[EDGE]),
    ("com.microsoft.emmx.dev", &[EDGE]),
    ("com.microsoft.emmx.canary", &[EDGE]),
    ("com.brave.browser", &[BRAVE]),
    ("com.brave.browser_beta", &[BRAVE]),
    ("com.brave.browser_nightly", &[BRAVE]),
    ("com.sec.android.app.sbrowser", &[SAMSUNG]),
    ("com.sec.android.app.sbrowser.beta", &[SAMSUNG]),
    ("com.opera.browser", &[OPERA]),
    ("com.opera.browser.beta", &[OPERA]),
    ("com.vivaldi.browser", &[VIVALDI]),
    ("com.vivaldi.browser.snapshot", &[VIVALDI]),
    ("com.duckduckgo.mobile.android", &[DUCKDUCKGO]),
];

/// Whether the app is one of them, by its name and by a certificate the system takes it under.
pub(super) fn trusts(package: &str, signers: &[Vec<u8>]) -> bool {
    BROWSERS.iter().any(|(name, known)| {
        *name == package
            && signers
                .iter()
                .any(|signer| known.contains(&spelled(signer).as_str()))
    })
}

fn spelled(signer: &[u8]) -> String {
    let bytes: Vec<String> = signer.iter().map(|byte| format!("{byte:02X}")).collect();
    bytes.join(":")
}

/// The list as Android takes it, so its own check of a page's origin is the same one.
#[must_use]
pub fn privileged_list() -> String {
    let apps: Vec<_> = BROWSERS
        .iter()
        .map(|(package, known)| {
            let signatures: Vec<_> = known
                .iter()
                .map(|signer| {
                    serde_json::json!({ "build": "release", "cert_fingerprint_sha256": signer })
                })
                .collect();
            serde_json::json!({
                "type": "android",
                "info": { "package_name": package, "signatures": signatures },
            })
        })
        .collect();
    serde_json::json!({ "apps": apps }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(spelled: &str) -> Vec<u8> {
        spelled
            .split(':')
            .map(|byte| u8::from_str_radix(byte, 16).expect("hex"))
            .collect()
    }

    #[test]
    fn a_browser_is_known_by_its_name_and_its_certificate() {
        for (package, known) in BROWSERS {
            for signer in known {
                assert_eq!(bytes(signer).len(), 32, "{package}");
                assert!(trusts(package, &[bytes(signer)]), "{package}");
            }
        }
        assert!(trusts("com.android.chrome", &[vec![1; 32], bytes(CHROME)]));
        assert!(!trusts("com.android.chrome", &[bytes(FIREFOX)]));
        assert!(!trusts("com.android.chrome", &[]));
        assert!(!trusts("com.android.chrome.evil", &[bytes(CHROME)]));
    }

    #[test]
    fn android_reads_the_same_list() {
        let list: serde_json::Value = serde_json::from_str(&privileged_list()).expect("json");
        assert_eq!(list["apps"].as_array().map(Vec::len), Some(BROWSERS.len()));
        assert_eq!(
            list["apps"][0]["info"]["package_name"],
            "com.android.chrome"
        );
        assert_eq!(
            list["apps"][0]["info"]["signatures"][0]["cert_fingerprint_sha256"],
            CHROME
        );
    }
}
