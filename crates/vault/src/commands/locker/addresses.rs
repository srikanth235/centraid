//! WHICH SAVED ADDRESS IS THE ONE IN FRONT OF THE MEMBER. A wrong yes hands a password to a stranger,
//! so an address that does not read cleanly matches nothing, and the member is asked instead.

use std::net::{Ipv4Addr, Ipv6Addr};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use unicode_normalization::UnicodeNormalization as _;

/// Suffixes that anyone can register under, so no login or passkey may be kept for one whole.
const SHARED_SUFFIXES: [&str; 46] = [
    "co.uk",
    "org.uk",
    "ac.uk",
    "gov.uk",
    "me.uk",
    "net.uk",
    "com.au",
    "net.au",
    "org.au",
    "edu.au",
    "gov.au",
    "co.jp",
    "ne.jp",
    "or.jp",
    "ac.jp",
    "go.jp",
    "co.nz",
    "org.nz",
    "govt.nz",
    "com.br",
    "org.br",
    "net.br",
    "co.in",
    "org.in",
    "net.in",
    "gov.in",
    "co.za",
    "org.za",
    "co.kr",
    "or.kr",
    "com.cn",
    "org.cn",
    "net.cn",
    "com.tw",
    "org.tw",
    "com.hk",
    "org.hk",
    "com.sg",
    "org.sg",
    "com.mx",
    "org.mx",
    "com.tr",
    "org.tr",
    "com.ar",
    "github.io",
    "blogspot.com",
];

const APP_SCHEME: &str = "androidapp://";
const SIGNER_BYTES: usize = 32;
const MAX_ADDRESS_BYTES: usize = 8 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scheme {
    Http,
    Https,
}

impl Scheme {
    const fn port(self) -> u16 {
        match self {
            Self::Http => 80,
            Self::Https => 443,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Host {
    Name(String),
    Number(String),
}

/// A website or an app, read strictly. `None` from [`Address::parse`] is an address nothing matches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address(Kind);

#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
    App(App),
    Site(Site),
}

/// An Android app. Anyone may give an app any name, so its name says which app it is only together with
/// the certificate it is signed by: `androidapp://<SHA-256 of it>@<package>`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct App {
    package: String,
    /// The one in use first. A saved address has one at most.
    signers: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Site {
    scheme: Option<Scheme>,
    host: Host,
    port: Option<u16>,
    path: String,
    query: String,
}

impl Address {
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        let raw = raw.trim();
        if raw.is_empty()
            || raw.len() > MAX_ADDRESS_BYTES
            || raw
                .chars()
                .any(|c| c == '\\' || c.is_control() || c.is_whitespace())
        {
            return None;
        }
        if raw
            .get(..APP_SCHEME.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(APP_SCHEME))
        {
            let rest = raw[APP_SCHEME.len()..].trim_end_matches('/');
            let (signer, package) = match rest.split_once('@') {
                Some((signer, package)) => (Some(signer), package),
                None => (None, rest),
            };
            let known = signer.is_none_or(|signer| {
                URL_SAFE_NO_PAD
                    .decode(signer)
                    .is_ok_and(|bytes| bytes.len() == SIGNER_BYTES)
            });
            return (known && is_package(package)).then(|| {
                Self(Kind::App(App {
                    package: package.to_owned(),
                    signers: signer.map(str::to_owned).into_iter().collect(),
                }))
            });
        }
        let (scheme, rest) = match raw.split_once("://") {
            Some((name, rest)) if name.eq_ignore_ascii_case("https") => (Some(Scheme::Https), rest),
            Some((name, rest)) if name.eq_ignore_ascii_case("http") => (Some(Scheme::Http), rest),
            Some((name, _)) if !name.contains(['/', '?', '#']) => return None,
            _ => (None, raw),
        };
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (authority, tail) = rest.split_at(end);
        let authority = authority.rsplit_once('@').map_or(authority, |(_, at)| at);
        let (host, port) = host_and_port(authority)?;
        let port = port.filter(|port| Some(*port) != scheme.map(Scheme::port));
        let tail = tail.split('#').next().unwrap_or_default();
        let (path, query) = tail.split_once('?').unwrap_or((tail, ""));
        Some(Self(Kind::Site(Site {
            scheme,
            host,
            port,
            path: if path.is_empty() { "/" } else { path }.to_owned(),
            query: query.to_owned(),
        })))
    }

    /// The Android app in front, by the SHA-256 of every certificate the system takes it under, the one in
    /// use first.
    #[must_use]
    pub fn app(package: &str, signers: &[Vec<u8>]) -> Option<Self> {
        is_package(package).then(|| {
            Self(Kind::App(App {
                package: package.to_owned(),
                signers: signers
                    .iter()
                    .filter(|signer| signer.len() == SIGNER_BYTES)
                    .map(|signer| URL_SAFE_NO_PAD.encode(signer))
                    .collect(),
            }))
        })
    }

    #[must_use]
    pub const fn is_app(&self) -> bool {
        matches!(self.0, Kind::App(_))
    }

    /// The address as a member is told it: the host as it is really registered, never the letters a
    /// look-alike name would draw, with a port when it is not the usual one.
    #[must_use]
    pub fn shown(&self) -> String {
        match &self.0 {
            Kind::App(app) => app.package.clone(),
            Kind::Site(site) => site.authority(),
        }
    }

    /// A first name for a login kept here: `harbour-rail.example` is "Harbour Rail". A name in other
    /// letters, a number or an app is told as it is registered.
    #[must_use]
    pub fn name(&self) -> String {
        let Kind::Site(Site {
            host: Host::Name(host),
            ..
        }) = &self.0
        else {
            return self.shown();
        };
        let labels: Vec<&str> = host.split('.').collect();
        let tail = labels.len().checked_sub(2).map(|at| {
            if is_shared_suffix(&labels[at..].join(".")) {
                3
            } else {
                2
            }
        });
        let Some(label) = tail
            .and_then(|tail| labels.len().checked_sub(tail))
            .map(|at| labels[at])
            .filter(|label| !label.starts_with("xn--"))
        else {
            return host.clone();
        };
        label
            .split(['-', '_'])
            .filter(|word| !word.is_empty())
            .map(|word| format!("{}{}", word[..1].to_ascii_uppercase(), &word[1..]))
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// What a new login keeps for this address: where it was used, without the page or its query.
    #[must_use]
    pub fn kept(&self) -> String {
        match &self.0 {
            Kind::App(app) => {
                let signer = app.signers.first().map(|signer| format!("{signer}@"));
                format!("{APP_SCHEME}{}{}", signer.unwrap_or_default(), app.package)
            }
            Kind::Site(site) => site.origin(),
        }
    }
}

impl App {
    /// A saved address with no certificate could be any app of that name, so it is never the one asked for.
    fn same(&self, saved: &Self) -> bool {
        self.package == saved.package
            && saved
                .signers
                .first()
                .is_some_and(|signer| self.signers.contains(signer))
    }
}

impl Site {
    fn authority(&self) -> String {
        let host = self.host.text();
        self.port
            .map_or_else(|| host.to_owned(), |port| format!("{host}:{port}"))
    }

    fn origin(&self) -> String {
        let scheme = match self.scheme {
            Some(Scheme::Http) => "http",
            _ => "https",
        };
        format!("{scheme}://{}", self.authority())
    }

    /// A page over plain http is read by anyone on the way, so it gets a login only when the member
    /// saved it for http.
    fn as_private_as(&self, saved: &Self) -> bool {
        self.scheme != Some(Scheme::Http) || saved.scheme == Some(Scheme::Http)
    }

    fn same_origin(&self, saved: &Self) -> bool {
        self.as_private_as(saved) && self.host == saved.host && self.port == saved.port
    }

    fn within(&self, saved: &Self) -> bool {
        if !self.as_private_as(saved) {
            return false;
        }
        match (&self.host, &saved.host) {
            (Host::Name(asked), Host::Name(kept)) if kept.contains('.') => {
                let kept = kept
                    .strip_prefix("www.")
                    .filter(|rest| rest.contains('.'))
                    .unwrap_or(kept);
                asked == kept || (!is_shared_suffix(kept) && is_subdomain(asked, kept))
            }
            _ => self.host == saved.host && self.port == saved.port,
        }
    }
}

impl Host {
    fn text(&self) -> &str {
        match self {
            Self::Name(text) | Self::Number(text) => text,
        }
    }
}

fn is_shared_suffix(name: &str) -> bool {
    SHARED_SUFFIXES.contains(&name)
}

fn is_subdomain(name: &str, parent: &str) -> bool {
    name.strip_suffix(parent)
        .is_some_and(|head| head.ends_with('.'))
}

fn is_package(package: &str) -> bool {
    package.contains('.')
        && package.split('.').all(|part| {
            part.starts_with(|c: char| c.is_ascii_alphabetic())
                && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
}

fn host_and_port(authority: &str) -> Option<(Host, Option<u16>)> {
    let (host, port) = if let Some(rest) = authority.strip_prefix('[') {
        let (inside, after) = rest.split_once(']')?;
        let number = inside.parse::<Ipv6Addr>().ok()?;
        let port = match after {
            "" => None,
            after => Some(after.strip_prefix(':')?),
        };
        (Host::Number(format!("[{number}]")), port)
    } else {
        let (host, port) = match authority.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        };
        (host_of(host)?, port)
    };
    let port = match port {
        None | Some("") => None,
        Some(digits) if digits.bytes().all(|b| b.is_ascii_digit()) => {
            Some(digits.parse::<u16>().ok().filter(|port| *port != 0)?)
        }
        Some(_) => return None,
    };
    Some((host, port))
}

fn host_of(raw: &str) -> Option<Host> {
    let raw = raw.strip_suffix('.').unwrap_or(raw);
    let labels = raw
        .split('.')
        .map(registered_label)
        .collect::<Option<Vec<_>>>()?;
    let name = labels.join(".");
    if name.len() > 253 {
        return None;
    }
    let last = labels.last()?;
    let numeric = last.bytes().all(|b| b.is_ascii_digit())
        || last
            .strip_prefix("0x")
            .is_some_and(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit()));
    if numeric {
        return name
            .parse::<Ipv4Addr>()
            .ok()
            .map(|number| Host::Number(number.to_string()));
    }
    Some(Host::Name(name))
}

/// One part of a name as the domain system registers it. Letters that only look like others are
/// other letters here, so a look-alike is another name.
fn registered_label(label: &str) -> Option<String> {
    let label = if label.is_ascii() {
        label.to_ascii_lowercase()
    } else {
        let lower: String = label
            .nfc()
            .collect::<String>()
            .to_lowercase()
            .nfc()
            .collect();
        if lower.starts_with("xn--")
            || lower.nfkc().ne(lower.chars())
            || !lower.chars().all(|c| c == '-' || is_word(c))
        {
            return None;
        }
        format!("xn--{}", punycode(&lower)?)
    };
    let plain = !label.is_empty()
        && label.len() <= 63
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    plain.then_some(label)
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || unicode_normalization::char::is_combining_mark(c)
}

/// RFC 3492, encoding only.
fn punycode(label: &str) -> Option<String> {
    const BASE: u32 = 36;
    const T_MIN: u32 = 1;
    const T_MAX: u32 = 26;
    let digit = |value: u32| char::from_digit(value, 36).map(|c| c.to_ascii_lowercase());
    let letter = |value: u32| match value {
        0..=25 => char::from_u32(u32::from(b'a') + value),
        _ => digit(value - 26),
    };
    let points: Vec<u32> = label.chars().map(u32::from).collect();
    let mut out: String = label.chars().filter(char::is_ascii).collect();
    let basic = u32::try_from(out.len()).ok()?;
    if basic > 0 {
        out.push('-');
    }
    let total = u32::try_from(points.len()).ok()?;
    let (mut n, mut delta, mut bias, mut handled) = (128_u32, 0_u32, 72_u32, basic);
    while handled < total {
        let next = points.iter().copied().filter(|p| *p >= n).min()?;
        delta = delta.checked_add((next - n).checked_mul(handled + 1)?)?;
        n = next;
        for point in &points {
            if *point < n {
                delta = delta.checked_add(1)?;
            }
            if *point != n {
                continue;
            }
            let mut left = delta;
            let mut k = BASE;
            loop {
                let threshold = k.saturating_sub(bias).clamp(T_MIN, T_MAX);
                if left < threshold {
                    break;
                }
                out.push(letter(threshold + (left - threshold) % (BASE - threshold))?);
                left = (left - threshold) / (BASE - threshold);
                k += BASE;
            }
            out.push(letter(left)?);
            let first = handled == basic;
            let mut scaled = if first { delta / 700 } else { delta / 2 };
            scaled += scaled / (handled + 1);
            let mut steps = 0;
            while scaled > ((BASE - T_MIN) * T_MAX) / 2 {
                scaled /= BASE - T_MIN;
                steps += BASE;
            }
            bias = steps + (BASE - T_MIN + 1) * scaled / (scaled + 38);
            delta = 0;
            handled += 1;
        }
        delta = delta.checked_add(1)?;
        n = n.checked_add(1)?;
    }
    Some(out)
}

/// Whether a login kept for `saved` under `mode` is for `asked`.
#[must_use]
pub fn matches(saved: &str, mode: Option<&str>, asked: &Address) -> bool {
    if mode == Some("never") {
        return false;
    }
    if mode == Some("regex") {
        return match &asked.0 {
            Kind::Site(site) => pattern_matches(saved, site),
            Kind::App(_) => false,
        };
    }
    let (saved, asked) = match (Address::parse(saved), &asked.0) {
        (Some(Address(Kind::App(saved))), Kind::App(asked)) => return asked.same(&saved),
        (Some(Address(Kind::Site(saved))), Kind::Site(asked)) => (saved, asked),
        _ => return false,
    };
    match mode {
        None | Some("domain") => asked.within(&saved),
        Some("host") => asked.same_origin(&saved),
        Some("starts_with") => asked.same_origin(&saved) && asked.path.starts_with(&saved.path),
        Some("exact") => {
            asked.scheme == saved.scheme
                && asked.same_origin(&saved)
                && asked.path == saved.path
                && asked.query == saved.query
        }
        _ => false,
    }
}

/// Whether a passkey for `rp_id` may be made or used on `origin`: https, and the site itself or a
/// name under it.
#[must_use]
pub fn passkey_allowed(rp_id: &str, origin: &str) -> bool {
    let (Some(rp), Some(Address(Kind::Site(site)))) = (passkey_site(rp_id), Address::parse(origin))
    else {
        return false;
    };
    let Host::Name(host) = &site.host else {
        return false;
    };
    site.scheme == Some(Scheme::Https) && (*host == rp || is_subdomain(host, &rp))
}

/// The one spelling a passkey's site is kept and compared in; `None` when it is no site of its own.
#[must_use]
pub fn passkey_site(rp_id: &str) -> Option<String> {
    let host = host_of(rp_id.trim())?;
    match host {
        Host::Name(name) if name.contains('.') && !is_shared_suffix(&name) => Some(name),
        _ => None,
    }
}

fn compile_pattern(pattern: &str) -> Option<jsonschema::Validator> {
    if pattern.is_empty() {
        return None;
    }
    let schema = serde_json::json!({ "type": "string", "pattern": pattern });
    jsonschema::validator_for(&schema).ok()
}

#[must_use]
pub fn is_valid_url_regex(pattern: &str) -> bool {
    compile_pattern(pattern).is_some()
}

/// The pattern must hold the whole address, and a dot in the page's path is offered as `%2E`: a loose
/// pattern then cannot find the saved host inside another site's path.
fn pattern_matches(pattern: &str, site: &Site) -> bool {
    if !is_valid_url_regex(pattern) {
        return false;
    }
    let Some(whole) = compile_pattern(&format!("^(?:{pattern})$")) else {
        return false;
    };
    let origin = site.origin();
    let page = format!("{origin}{}", site.path.replace('.', "%2E"));
    [origin, page]
        .into_iter()
        .any(|address| whole.is_valid(&serde_json::Value::String(address)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(saved: &str, mode: Option<&str>, asked: &str) -> bool {
        Address::parse(asked).is_some_and(|asked| matches(saved, mode, &asked))
    }

    fn shown(raw: &str) -> Option<String> {
        Address::parse(raw).map(|address| address.shown())
    }

    #[test]
    fn a_new_login_is_named_after_its_site() {
        for (raw, name) in [
            ("https://www.harbour-rail.example/login", "Harbour Rail"),
            ("https://bank.co.uk", "Bank"),
            ("https://alex.github.io", "Alex"),
            ("https://co.uk", "co.uk"),
            ("https://localhost:8080", "localhost"),
            ("https://192.0.2.7", "192.0.2.7"),
            ("https://b\u{fc}cher.example", "xn--bcher-kva.example"),
            ("androidapp://com.harbour.rail", "com.harbour.rail"),
        ] {
            assert_eq!(Address::parse(raw).expect(raw).name(), name, "{raw}");
        }
    }

    #[test]
    fn a_malformed_address_is_no_address() {
        for raw in [
            "",
            "   ",
            "https://",
            "https:///login",
            "https://:443",
            "https://harbour rail.example",
            "https://harbour-rail.example\\@evil.test",
            "https://harbour-rail.example\n.evil.test",
            "https://harbour-rail..example",
            "https://.harbour-rail.example",
            "https://-harbour.example",
            "https://harbour%2Erail.example",
            "https://harbour-rail.example:0",
            "https://harbour-rail.example:99999",
            "https://harbour-rail.example:+443",
            "https://harbour-rail.example:44a",
            "https://[::1",
            "https://[::1]x",
            "https://[fe80::1%25en0]",
            "https://1.2.3",
            "https://1.2.3.4.5",
            "https://0x7f.1",
            "https://010.0.0.1",
            "https://256.1.1.1",
            "javascript://harbour-rail.example",
            "ftp://harbour-rail.example",
            "androidapp://",
            "androidapp://harbour",
            "androidapp://com.harbour-rail",
            "androidapp://com.harbour.rail@evil",
        ] {
            assert_eq!(Address::parse(raw), None, "{raw:?}");
        }
        let long = format!("https://{}.example", "a".repeat(64));
        assert_eq!(Address::parse(&long), None);
        assert_eq!(
            Address::parse(&format!(
                "https://harbour-rail.example/{}",
                "a".repeat(9000)
            )),
            None
        );
    }

    #[test]
    fn an_address_is_shown_as_it_is_registered() {
        for (raw, said) in [
            (
                "HTTPS://Harbour-Rail.Example./login?next=x",
                "harbour-rail.example",
            ),
            ("http://harbour-rail.example:80", "harbour-rail.example"),
            (
                "https://harbour-rail.example:8443/",
                "harbour-rail.example:8443",
            ),
            ("https://harbour-rail.example@evil.test/", "evil.test"),
            ("https://bücher.example", "xn--bcher-kva.example"),
            ("https://xn--bcher-kva.example", "xn--bcher-kva.example"),
            ("https://[2001:DB8:0::1]:8080", "[2001:db8::1]:8080"),
            ("192.168.1.1", "192.168.1.1"),
            ("androidapp://com.harbour.rail/", "com.harbour.rail"),
        ] {
            assert_eq!(shown(raw).as_deref(), Some(said), "{raw}");
        }
    }

    #[test]
    fn names_encode_as_the_published_samples_do() {
        for (plain, encoded) in [
            ("bücher", "bcher-kva"),
            ("münchen", "mnchen-3ya"),
            ("他们为什么不说中文", "ihqwcrb4cv8a8dqg056pqjye"),
            (
                "почемужеонинеговорятпорусски",
                "b1abfaaepdrnnbgefbadotcwatmq2g4l",
            ),
            ("例え", "r8jz45g"),
        ] {
            assert_eq!(punycode(plain).as_deref(), Some(encoded), "{plain}");
        }
    }

    #[test]
    fn a_look_alike_name_is_another_name() {
        let saved = "https://harbour-rail.example";
        for asked in [
            "https://hаrbour-rail.example",
            "https://harbour-rаil.example",
            "https://harb0ur-rail.example",
            "https://harbour-rail.example.evil.test",
            "https://harbour-rail-example.evil.test",
            "https://evilharbour-rail.example",
            "https://evil.test/harbour-rail.example",
            "https://evil.test/?u=https://harbour-rail.example",
            "https://evil.test#harbour-rail.example",
            "https://harbour-rail.example@evil.test",
            "https://harbour-rail.example:pw@evil.test",
        ] {
            for mode in [None, Some("host"), Some("starts_with"), Some("exact")] {
                assert!(!hit(saved, mode, asked), "{mode:?} {asked}");
            }
        }
        assert!(hit(
            "https://bücher.example",
            None,
            "https://xn--bcher-kva.example/a"
        ));
        assert!(hit(
            "https://BÜCHER.example",
            None,
            "https://bücher.example"
        ));
        assert!(!hit(
            "https://bucher.example",
            None,
            "https://bücher.example"
        ));
    }

    #[test]
    fn the_default_rule_covers_names_under_the_saved_one_and_never_beside_or_above_it() {
        let saved = "https://harbour-rail.example/login";
        assert!(hit(saved, None, "https://harbour-rail.example"));
        assert!(hit(saved, None, "https://www.harbour-rail.example/a?b"));
        assert!(hit(saved, None, "https://a.b.harbour-rail.example:8443"));
        assert!(hit(saved, None, "harbour-rail.example"));
        assert!(hit(
            "https://www.harbour-rail.example",
            None,
            "https://harbour-rail.example"
        ));
        assert!(hit(
            "harbour-rail.example",
            Some("domain"),
            "https://harbour-rail.example"
        ));

        let login = "https://login.harbour-rail.example";
        assert!(!hit(login, None, "https://harbour-rail.example"));
        assert!(!hit(login, None, "https://blog.harbour-rail.example"));
        assert!(!hit("https://shop.com.ar", None, "https://other.com.ar"));
        assert!(!hit("https://com.ar", None, "https://other.com.ar"));
        assert!(!hit(
            "https://www.github.io",
            None,
            "https://other.github.io"
        ));
        assert!(!hit("example", None, "https://harbour-rail.example"));
    }

    #[test]
    fn a_plain_page_gets_only_a_login_saved_for_plain_pages() {
        for mode in [None, Some("host"), Some("starts_with"), Some("exact")] {
            assert!(!hit(
                "https://harbour-rail.example",
                mode,
                "http://harbour-rail.example"
            ));
            assert!(!hit(
                "harbour-rail.example",
                mode,
                "http://harbour-rail.example"
            ));
        }
        assert!(hit(
            "http://harbour-rail.example",
            None,
            "http://harbour-rail.example"
        ));
        assert!(hit(
            "http://harbour-rail.example",
            None,
            "https://harbour-rail.example"
        ));
    }

    #[test]
    fn numbers_and_bare_names_match_only_themselves_with_their_port() {
        for (saved, other) in [
            ("http://192.168.1.1", "http://192.168.1.10"),
            ("http://192.168.1.1", "http://192.168.1.1:8080"),
            ("http://192.168.1.1", "http://a.192.168.1.1.evil.test"),
            ("http://168.1.1.1", "http://192.168.1.1"),
            ("http://[::1]", "http://[::2]"),
            ("http://router", "http://evil.router"),
            ("http://localhost:3000", "http://localhost:4000"),
        ] {
            assert!(hit(saved, None, saved), "{saved}");
            assert!(!hit(saved, None, other), "{saved} {other}");
        }
        assert!(hit("http://[0:0::1]", None, "http://[::1]"));
    }

    #[test]
    fn the_narrow_rules_hold_the_host_the_port_and_the_path() {
        let host = Some("host");
        assert!(hit("https://a.example", host, "https://a.example:443/x"));
        assert!(!hit("https://a.example", host, "https://a.example:8443"));
        assert!(!hit("https://a.example", host, "https://b.a.example"));
        let starts = Some("starts_with");
        assert!(hit(
            "https://a.example/app/",
            starts,
            "https://a.example/app/in"
        ));
        assert!(!hit(
            "https://a.example/app/",
            starts,
            "https://a.example/other"
        ));
        assert!(!hit(
            "https://a.example",
            starts,
            "https://a.example.evil.test"
        ));
        assert!(!hit(
            "https://a.example",
            starts,
            "https://a.example@evil.test"
        ));
        let exact = Some("exact");
        assert!(hit(
            "https://a.example/in?x=1",
            exact,
            "https://a.example/in?x=1"
        ));
        assert!(!hit(
            "https://a.example/in?x=1",
            exact,
            "https://a.example/in"
        ));
        assert!(!hit("a.example", exact, "https://a.example"));
        assert!(!hit(
            "https://a.example",
            Some("never"),
            "https://a.example"
        ));
        assert!(!hit(
            "https://a.example",
            Some("unknown"),
            "https://a.example"
        ));
    }

    #[test]
    fn a_pattern_must_hold_the_whole_address_and_never_finds_a_host_in_a_path() {
        let rule = Some("regex");
        let tight = r"^https://[a-z]+\.harbour-rail\.example/auth$";
        assert!(hit(tight, rule, "https://portal.harbour-rail.example/auth"));
        assert!(!hit(
            tight,
            rule,
            "https://portal.harbour-rail.example/other"
        ));
        let loose = r"https://.*\.harbour-rail\.example/.*";
        assert!(hit(loose, rule, "https://a.harbour-rail.example/in"));
        assert!(!hit(
            loose,
            rule,
            "https://evil.test/a.harbour-rail.example/in"
        ));
        assert!(!hit(
            loose,
            rule,
            "https://evil.test/?a.harbour-rail.example/in"
        ));
        for bare in [
            r"harbour-rail\.example",
            "harbour-rail.example",
            ".*harbour-rail.example",
        ] {
            assert!(
                !hit(bare, rule, "https://evil.test/harbour-rail.example"),
                "{bare}"
            );
            assert!(
                !hit(bare, rule, "https://harbour-rail.example.evil.test"),
                "{bare}"
            );
        }
        assert!(!hit(r"https://a)|(.*", rule, "https://evil.test"));
        assert!(!hit("[", rule, "https://evil.test"));
        assert!(!hit("", rule, "https://evil.test"));
        assert!(!hit(".*", rule, "androidapp://com.harbour.rail"));
    }

    #[test]
    fn an_app_is_only_the_app_it_was_saved_as() {
        let (now, before, other) = (vec![1; 32], vec![2; 32], vec![3; 32]);
        let app = |package: &str, signers: &[&Vec<u8>]| {
            let signers: Vec<_> = signers.iter().map(|signer| (*signer).clone()).collect();
            Address::app(package, &signers).expect("an app")
        };
        let front = app("com.harbour.rail", &[&now, &before]);
        let saved = front.kept();
        assert_eq!(
            Address::parse(&saved).map(|saved| saved.kept()),
            Some(saved.clone())
        );
        assert_eq!(front.shown(), "com.harbour.rail");
        assert!(matches(&saved, None, &front));
        let older = app("com.harbour.rail", &[&before]).kept();
        assert!(matches(&older, None, &front), "it was signed anew");
        for asked in [
            app("com.harbour.rail", &[&other]),
            app("com.harbour.rail", &[&vec![1; 31]]),
            app("com.harbour.rail", &[]),
            app("com.Harbour.rail", &[&now]),
            app("com.harbour.rail.evil", &[&now]),
        ] {
            assert!(!matches(&saved, None, &asked), "{asked:?}");
        }
        let unsigned = "androidapp://com.harbour.rail";
        assert!(!matches(unsigned, None, &front));
        assert!(!matches(unsigned, None, &app("com.harbour.rail", &[])));
        assert!(!hit(&saved, None, "https://com.harbour.rail"));
        assert!(!hit("rail.example", None, "androidapp://rail.example"));
    }

    #[test]
    fn a_passkey_belongs_to_its_site_over_https_and_to_nothing_wider() {
        for origin in [
            "https://harbour-rail.example",
            "https://a.harbour-rail.example:8443",
        ] {
            assert!(passkey_allowed("harbour-rail.example", origin), "{origin}");
        }
        for (rp, origin) in [
            ("harbour-rail.example", "http://harbour-rail.example"),
            ("harbour-rail.example", "harbour-rail.example"),
            ("harbour-rail.example", "https://evil.test"),
            ("harbour-rail.example", "https://evilharbour-rail.example"),
            (
                "harbour-rail.example",
                "https://harbour-rail.example.evil.test",
            ),
            ("a.harbour-rail.example", "https://harbour-rail.example"),
            ("example", "https://harbour-rail.example"),
            ("co.uk", "https://harbour.co.uk"),
            ("192.168.1.1", "https://192.168.1.1"),
            (
                "https://harbour-rail.example",
                "https://harbour-rail.example",
            ),
            ("harbour-rail.example/x", "https://harbour-rail.example"),
            ("", "https://harbour-rail.example"),
            ("harbour-rail.example", "androidapp://com.harbour.rail"),
        ] {
            assert!(!passkey_allowed(rp, origin), "{rp} {origin}");
        }
        assert_eq!(
            passkey_site(" Bücher.Example ").as_deref(),
            Some("xn--bcher-kva.example")
        );
    }
}
