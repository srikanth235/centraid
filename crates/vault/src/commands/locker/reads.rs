//! What a screen, the autofill service and passkey sign-in ask Locker, as plain functions over a
//! connection (`Vault::read(|c| reads::…(c, …))`). None of them returns a sealed value: a sealed
//! field is a bit (`sealed`), and its ciphertext leaves only through the custody doors the core
//! opens behind the member's unlock.

use rusqlite::{Connection, OptionalExtension};

use crate::error::Result;

use super::schema::{expiry_display, is_month_key, is_sealed_kind};

/// The statement behind [`items_for_identifier`]: the url index, `locker_item_field_by_url`.
/// `{marks}` is a list of `?`, one per candidate spelling.
#[must_use]
pub fn items_for_urls_sql(candidates: usize) -> String {
    let marks = vec!["?"; candidates.max(1)].join(", ");
    format!(
        "SELECT f.item_id, f.value_text, f.match_mode
           FROM locker_item_field f JOIN entity e ON e.id = f.item_id
          WHERE f.kind = 'url'
            AND (f.match_mode IS NULL OR f.match_mode IN ('domain', 'host', 'exact'))
            AND f.value_text COLLATE NOCASE IN ({marks})
            AND e.deleted_at IS NULL"
    )
}

/// The statement behind pattern-matched URLs (`starts_with`, `regex`), served by the partial
/// index `locker_item_field_by_url_pattern`.
pub const ITEMS_FOR_URL_PATTERNS_SQL: &str =
    "SELECT f.item_id, f.value_text, f.match_mode
       FROM locker_item_field f JOIN entity e ON e.id = f.item_id
      WHERE f.kind = 'url'
        AND f.match_mode IN ('starts_with', 'regex')
        AND e.deleted_at IS NULL";

#[derive(Debug, Clone, PartialEq, Eq)]
enum ParsedUri {
    AndroidApp {
        pkg: String,
    },
    Web {
        scheme: Option<String>,
        host: String,
        port: Option<u16>,
        norm_port: Option<u16>,
        rest: String,
    },
}

fn parse_uri(raw: &str) -> Option<ParsedUri> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if s.len() >= 13 && s[..13].eq_ignore_ascii_case("androidapp://") {
        let pkg = s[13..]
            .split(['/', '?', '#'])
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if pkg.is_empty() {
            return None;
        }
        return Some(ParsedUri::AndroidApp { pkg });
    }
    let (scheme, after_scheme) = match s.split_once("://") {
        Some((sch, rest)) if !sch.is_empty() && !sch.contains(['/', '?', '#', ':']) => {
            (Some(sch.to_ascii_lowercase()), rest)
        }
        Some(_) => return None,
        None => (None, s),
    };
    let (authority_raw, rest) = match after_scheme.find(['/', '?', '#']) {
        Some(idx) => (&after_scheme[..idx], &after_scheme[idx..]),
        None => (after_scheme, ""),
    };
    let authority = authority_raw
        .rsplit_once('@')
        .map_or(authority_raw, |(_, host)| host);
    if authority.is_empty() {
        return None;
    }
    let (host, port) = if authority.starts_with('[') {
        let end = authority.find(']')?;
        let host = authority[..=end].to_ascii_lowercase();
        let tail = &authority[end + 1..];
        let port = if let Some(p) = tail.strip_prefix(':') {
            if p.is_empty() {
                None
            } else {
                Some(p.parse::<u16>().ok()?)
            }
        } else if tail.is_empty() {
            None
        } else {
            return None;
        };
        (host, port)
    } else if let Some((h, p)) = authority.split_once(':') {
        let host = h.trim_end_matches('.').to_ascii_lowercase();
        let port = if p.is_empty() {
            None
        } else {
            Some(p.parse::<u16>().ok()?)
        };
        (host, port)
    } else {
        (authority.trim_end_matches('.').to_ascii_lowercase(), None)
    };
    if host.is_empty() {
        return None;
    }
    let norm_port = match (scheme.as_deref(), port) {
        (Some("http"), Some(80)) | (Some("https"), Some(443)) => None,
        (_, explicit) => explicit,
    };
    Some(ParsedUri::Web {
        scheme,
        host,
        port,
        norm_port,
        rest: rest.to_owned(),
    })
}

fn android_package(uri: &ParsedUri) -> Option<&str> {
    match uri {
        ParsedUri::AndroidApp { pkg } => Some(pkg.as_str()),
        ParsedUri::Web {
            scheme: None,
            host,
            port: None,
            rest,
            ..
        } if rest.is_empty() => Some(host.as_str()),
        ParsedUri::Web { .. } => None,
    }
}

fn is_two_label_public_suffix(two: &str) -> bool {
    matches!(
        two,
        "co.uk"
            | "org.uk"
            | "ac.uk"
            | "gov.uk"
            | "me.uk"
            | "net.uk"
            | "com.au"
            | "net.au"
            | "org.au"
            | "edu.au"
            | "gov.au"
            | "co.jp"
            | "ne.jp"
            | "or.jp"
            | "ac.jp"
            | "go.jp"
            | "co.nz"
            | "org.nz"
            | "govt.nz"
            | "com.br"
            | "org.br"
            | "net.br"
            | "co.in"
            | "org.in"
            | "net.in"
            | "gov.in"
            | "co.za"
            | "org.za"
            | "co.kr"
            | "or.kr"
            | "com.cn"
            | "org.cn"
            | "net.cn"
            | "com.tw"
            | "org.tw"
            | "com.hk"
            | "org.hk"
            | "com.sg"
            | "org.sg"
            | "com.mx"
            | "org.mx"
            | "com.tr"
            | "org.tr"
    )
}

fn is_ip_host(host: &str) -> bool {
    host.starts_with('[') || host.bytes().all(|b| b.is_ascii_digit() || b == b'.')
}

fn base_domain(host: &str) -> &str {
    if is_ip_host(host) {
        return host;
    }
    let mut dots = host.rmatch_indices('.').map(|(idx, _)| idx);
    let Some(_) = dots.next() else {
        return host;
    };
    let Some(second_last) = dots.next() else {
        return host;
    };
    let two = &host[second_last + 1..];
    if is_two_label_public_suffix(two) {
        match dots.next() {
            Some(third_last) => &host[third_last + 1..],
            None => host,
        }
    } else {
        two
    }
}

fn push_web_variants(found: &mut Vec<String>, authority: &str) {
    for scheme in ["", "https://", "http://"] {
        for slash in ["", "/"] {
            found.push(format!("{scheme}{authority}{slash}"));
        }
    }
}

/// The spellings a stored address may have for a site or an app identifier: exact form,
/// normalized `androidapp://` / bare package cross-match, host variants, and parent domain
/// suffixes for `locker_item_field_by_url` lookup.
#[must_use]
pub fn url_candidates(identifier: &str) -> Vec<String> {
    let asked = identifier.trim();
    if asked.is_empty() {
        return Vec::new();
    }
    let mut found = vec![asked.to_owned()];
    match parse_uri(asked) {
        Some(ParsedUri::AndroidApp { pkg }) => {
            found.push(format!("androidapp://{pkg}"));
            found.push(format!("androidapp://{pkg}/"));
            found.push(pkg);
        }
        Some(ParsedUri::Web {
            scheme,
            host,
            port,
            rest,
            ..
        }) => {
            let trimmed = asked.trim_end_matches('/');
            if !trimmed.is_empty() {
                found.push(trimmed.to_owned());
                found.push(format!("{trimmed}/"));
            }
            if let Some(port) = port {
                push_web_variants(&mut found, &format!("{host}:{port}"));
            }
            push_web_variants(&mut found, &host);
            if scheme.is_none() && port.is_none() && rest.is_empty() {
                found.push(format!("androidapp://{host}"));
                found.push(format!("androidapp://{host}/"));
            }
            if !is_ip_host(&host) {
                let min_len = base_domain(&host).len();
                for (dot, _) in host.match_indices('.') {
                    let suffix = &host[dot + 1..];
                    if suffix.len() < min_len {
                        break;
                    }
                    push_web_variants(&mut found, suffix);
                }
            }
        }
        None => {
            let bare = asked
                .split_once("://")
                .map_or(asked, |(_, rest)| rest)
                .trim_end_matches('/');
            if !bare.is_empty() {
                push_web_variants(&mut found, bare);
            }
        }
    }
    found.retain(|candidate| !candidate.is_empty());
    found.sort();
    found.dedup();
    found
}

fn compile_url_regex(pattern: &str) -> Option<jsonschema::Validator> {
    if pattern.is_empty() {
        return None;
    }
    let schema = serde_json::json!({ "type": "string", "pattern": pattern });
    jsonschema::validator_for(&schema).ok()
}

pub(super) fn is_valid_url_regex(pattern: &str) -> bool {
    compile_url_regex(pattern).is_some()
}

fn regex_matches(pattern: &str, text: &str) -> bool {
    compile_url_regex(pattern)
        .is_some_and(|validator| validator.is_valid(&serde_json::Value::String(text.to_owned())))
}

fn normalize_scheme_host(raw: &str) -> String {
    match parse_uri(raw) {
        Some(ParsedUri::AndroidApp { pkg }) => format!("androidapp://{pkg}"),
        Some(ParsedUri::Web {
            scheme,
            host,
            port,
            rest,
            ..
        }) => {
            let mut out = String::new();
            if let Some(s) = scheme {
                out.push_str(&s);
                out.push_str("://");
            }
            out.push_str(&host);
            if let Some(p) = port {
                out.push(':');
                out.push_str(&p.to_string());
            }
            out.push_str(&rest);
            out
        }
        None => raw.trim().to_owned(),
    }
}

fn exact_matches(stored: &str, ident: &str) -> bool {
    match (parse_uri(stored), parse_uri(ident)) {
        (Some(ParsedUri::AndroidApp { pkg: a }), Some(ParsedUri::AndroidApp { pkg: b })) => {
            a == b
        }
        (
            Some(ParsedUri::Web {
                scheme: sa,
                host: ha,
                port: pa,
                rest: ra,
                ..
            }),
            Some(ParsedUri::Web {
                scheme: sb,
                host: hb,
                port: pb,
                rest: rb,
                ..
            }),
        ) => sa == sb && ha == hb && pa == pb && ra == rb,
        _ => stored.trim() == ident.trim(),
    }
}

fn host_matches(stored: &str, ident: &str) -> bool {
    match (parse_uri(stored), parse_uri(ident)) {
        (Some(ParsedUri::AndroidApp { pkg }), Some(other))
        | (Some(other), Some(ParsedUri::AndroidApp { pkg })) => {
            android_package(&other) == Some(pkg.as_str())
        }
        (
            Some(ParsedUri::Web {
                host: ha,
                norm_port: pa,
                ..
            }),
            Some(ParsedUri::Web {
                host: hb,
                norm_port: pb,
                ..
            }),
        ) => ha == hb && pa == pb,
        _ => false,
    }
}

fn domain_matches(stored: &str, ident: &str) -> bool {
    match (parse_uri(stored), parse_uri(ident)) {
        (Some(ParsedUri::AndroidApp { pkg }), Some(other))
        | (Some(other), Some(ParsedUri::AndroidApp { pkg })) => {
            android_package(&other) == Some(pkg.as_str())
        }
        (Some(ParsedUri::Web { host: ha, .. }), Some(ParsedUri::Web { host: hb, .. })) => {
            base_domain(&ha) == base_domain(&hb)
        }
        _ => false,
    }
}

fn candidate_matches(stored: &str, match_mode: Option<&str>, ident: &str) -> bool {
    match match_mode {
        None | Some("domain") => domain_matches(stored, ident),
        Some("host") => host_matches(stored, ident),
        Some("exact") => exact_matches(stored, ident),
        _ => false,
    }
}

/// The live items that hold an address for this site or app identifier, by id. Never a trashed
/// item; an archived one is still found.
///
/// # Errors
/// SQLite's refusal.
pub fn items_for_identifier(connection: &Connection, identifier: &str) -> Result<Vec<String>> {
    let asked = identifier.trim();
    if asked.is_empty() {
        return Ok(Vec::new());
    }
    let candidates = url_candidates(asked);
    let mut found = Vec::new();
    if !candidates.is_empty() {
        let mut statement = connection.prepare_cached(&items_for_urls_sql(candidates.len()))?;
        let rows = statement.query_map(rusqlite::params_from_iter(candidates.iter()), |row| {
            Ok((
                crate::id::get_id(row, 0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })?;
        for row in rows {
            let (item_id, value_text, match_mode) = row?;
            if let Some(stored) = value_text
                && candidate_matches(&stored, match_mode.as_deref(), asked)
            {
                found.push(item_id);
            }
        }
    }

    let mut pattern_stmt = connection.prepare_cached(ITEMS_FOR_URL_PATTERNS_SQL)?;
    let pattern_rows = pattern_stmt.query_map([], |row| {
        Ok((
            crate::id::get_id(row, 0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, Option<String>>(2)?,
        ))
    })?;
    let norm_asked = normalize_scheme_host(asked);
    for row in pattern_rows {
        let (item_id, value_text, match_mode) = row?;
        let Some(pattern) = value_text else {
            continue;
        };
        let matched = match match_mode.as_deref() {
            Some("starts_with") => {
                let norm_pattern = normalize_scheme_host(&pattern);
                norm_asked.starts_with(&norm_pattern)
            }
            Some("regex") => regex_matches(&pattern, asked),
            _ => false,
        };
        if matched {
            found.push(item_id);
        }
    }

    found.sort();
    found.dedup();
    Ok(found)
}

/// One passkey as sign-in finds it: which one, on which item. Never its key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasskeyRef {
    pub passkey_id: String,
    pub item_id: String,
    pub rp_name: Option<String>,
    pub credential_id: Option<String>,
    pub user_handle: Option<String>,
    pub user_name: Option<String>,
    pub display_name: Option<String>,
    pub sign_count: i64,
}

/// The passkeys held for a site (`rp_id`), across every live item, by `locker_item_passkey_by_rp`.
///
/// # Errors
/// SQLite's refusal.
pub fn passkeys_for_rp(connection: &Connection, rp_id: &str) -> Result<Vec<PasskeyRef>> {
    let mut statement = connection.prepare_cached(
        "SELECT p.id, p.item_id, p.rp_name, p.credential_id, p.user_handle, p.user_name,
                p.display_name, p.sign_count
           FROM locker_item_passkey p JOIN entity e ON e.id = p.item_id
          WHERE p.rp_id = ?1 AND e.deleted_at IS NULL",
    )?;
    let mut found: Vec<PasskeyRef> = statement
        .query_map([rp_id.trim()], |row| {
            Ok(PasskeyRef {
                passkey_id: crate::id::get_id(row, 0)?,
                item_id: crate::id::get_id(row, 1)?,
                rp_name: row.get(2)?,
                credential_id: row.get(3)?,
                user_handle: row.get(4)?,
                user_name: row.get(5)?,
                display_name: row.get(6)?,
                sign_count: row.get(7)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    found.sort_by(|a, b| a.passkey_id.cmp(&b.passkey_id));
    Ok(found)
}

/// One field of an item, as a screen draws it.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldView {
    pub field_id: String,
    pub field_key: Option<String>,
    pub section: String,
    pub label: String,
    pub kind: String,
    /// A plain field's value, as it is kept. `None` for a sealed field.
    pub value: Option<String>,
    /// How the screen shows a plain value: a card's expiry as `MM/YY`, else the value.
    pub display: Option<String>,
    /// Match rule for a `url` field (`domain`, `host`, `starts_with`, `exact`, `regex`, `never`).
    pub match_mode: Option<String>,
    /// Whether the field holds a secret (a bit: the value is not here).
    pub sealed: bool,
    /// When a secret's value last changed.
    pub value_set_at: Option<String>,
}

/// An item's fields in order, with no sealed value in them.
///
/// # Errors
/// SQLite's refusal.
pub fn fields_of(connection: &Connection, item_id: &str) -> Result<Vec<FieldView>> {
    let Some(item_id_bytes) = crate::id::try_parse_id_bytes(item_id) else {
        return Ok(Vec::new());
    };
    let item_type: Option<String> = connection
        .query_row(
            "SELECT type FROM locker_item WHERE id = ?1",
            [item_id_bytes.as_slice()],
            |row| row.get(0),
        )
        .optional()?;
    let item_type = item_type.unwrap_or_default();
    let mut statement = connection.prepare_cached(
        "SELECT id, field_key, section, label, kind, value_text, match_mode, value_set_at
           FROM locker_item_field WHERE item_id = ?1 ORDER BY position, id",
    )?;
    let rows = statement.query_map([item_id_bytes.as_slice()], |row| {
        let kind: String = row.get(4)?;
        let key: Option<String> = row.get(1)?;
        let value: Option<String> = row.get(5)?;
        let display = match (&key, &value) {
            (Some(key), Some(value)) if is_month_key(&item_type, key) => expiry_display(value),
            _ => value.clone(),
        };
        Ok(FieldView {
            field_id: crate::id::get_id(row, 0)?,
            field_key: key,
            section: row.get(2)?,
            label: row.get(3)?,
            sealed: is_sealed_kind(&kind),
            kind,
            value,
            display,
            match_mode: row.get(6)?,
            value_set_at: row
                .get::<_, Option<i64>>(7)?
                .map(crate::clock::format_iso_ms),
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
