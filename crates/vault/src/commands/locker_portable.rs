use std::collections::HashMap;
use std::fmt;
use std::io::{self, BufRead, Read};

use serde::Deserialize;
use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};
use zeroize::{Zeroize, Zeroizing};

use crate::clock::format_iso_ms;
use crate::commands::locker::{
    PLAIN_VALUE_BUDGET_BYTES, SEALED_VALUE_BUDGET_BYTES, normalise_date,
};
use crate::commands::txn_import::csv_reader;
use crate::custody::locker_key::is_locker_ciphertext;

pub const MAX_IMPORT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_IMPORT_ITEMS: usize = 50_000;
const MAX_FIELDS_PER_ITEM: usize = 200;
const MAX_HISTORY_PER_ITEM: usize = 200;
const MAX_TITLE_CHARS: usize = 1_000;
const MAX_LABEL_CHARS: usize = 200;
const MAX_CSV_RECORD_BYTES: usize = 1024 * 1024;

const ENCRYPTED_SENTINEL: &str = "__CENTRAID_BW_ENCRYPTED__";
const TOO_MANY_ITEMS_SENTINEL: &str = "__CENTRAID_TOO_MANY_ITEMS__";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportFormat {
    BitwardenJson,
    BitwardenCsv,
    ChromeCsv,
    FirefoxCsv,
    SafariCsv,
}

impl ImportFormat {
    #[must_use]
    pub const fn is_csv(self) -> bool {
        !matches!(self, Self::BitwardenJson)
    }

    #[must_use]
    pub const fn default_label(self) -> &'static str {
        match self {
            Self::BitwardenJson => "bitwarden.json",
            Self::BitwardenCsv => "bitwarden.csv",
            Self::ChromeCsv => "passwords.csv",
            Self::FirefoxCsv => "logins.csv",
            Self::SafariCsv => "Passwords.csv",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum ImportedValue {
    Plain(String),
    Secret(Zeroizing<String>),
}

impl fmt::Debug for ImportedValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Plain(value) => f.debug_tuple("Plain").field(value).finish(),
            Self::Secret(_) => f.write_str("Secret([REDACTED])"),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ImportedField {
    pub field_key: Option<String>,
    pub label: Option<String>,
    pub kind: String,
    pub value: ImportedValue,
    pub match_mode: Option<String>,
}

impl fmt::Debug for ImportedField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImportedField")
            .field("field_key", &self.field_key)
            .field("label", &self.label)
            .field("kind", &self.kind)
            .field("value", &self.value)
            .field("match_mode", &self.match_mode)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ImportedPasswordHistory {
    pub value: Zeroizing<String>,
    pub last_used_at: Option<String>,
}

impl fmt::Debug for ImportedPasswordHistory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImportedPasswordHistory")
            .field("value", &"[REDACTED]")
            .field("last_used_at", &self.last_used_at)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ImportedItem {
    pub item_type: String,
    pub title: String,
    pub favorite: bool,
    pub reprompt: bool,
    pub fields: Vec<ImportedField>,
    pub password_history: Vec<ImportedPasswordHistory>,
}

impl fmt::Debug for ImportedItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImportedItem")
            .field("item_type", &self.item_type)
            .field("title", &self.title)
            .field("favorite", &self.favorite)
            .field("reprompt", &self.reprompt)
            .field("fields", &self.fields)
            .field("password_history", &self.password_history)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportWarning {
    pub item_index: usize,
    pub title: String,
    pub reason: String,
}

#[derive(Debug)]
pub struct ParsedImport {
    pub format: ImportFormat,
    pub arrived_label: String,
    pub items: Vec<ImportedItem>,
    pub warnings: Vec<ImportWarning>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ImportRefusal {
    #[error("this file is larger than the 16 MiB import limit")]
    TooLarge,
    #[error("too many items in one import file")]
    TooManyItems,
    #[error("this file is not valid UTF-8 text")]
    InvalidUtf8,
    #[error(
        "This Bitwarden export is encrypted. Export an unencrypted JSON file from Bitwarden and try again."
    )]
    EncryptedBitwardenJson,
    #[error(
        "this file does not match any supported password export (Bitwarden JSON/CSV, Chrome, Firefox, or Safari CSV)"
    )]
    UnrecognizedFormat,
    #[error("could not read this JSON export: {0}")]
    MalformedJson(String),
    #[error("could not read this CSV export: {0}")]
    MalformedCsv(String),
    #[error("could not read the import stream: {0}")]
    Io(String),
}

/// Validates a regex pattern using the same `jsonschema` engine as `locker::reads`.
#[must_use]
pub fn is_valid_url_regex(pattern: &str) -> bool {
    if pattern.is_empty() {
        return false;
    }
    let schema = serde_json::json!({ "type": "string", "pattern": pattern });
    jsonschema::validator_for(&schema).is_ok()
}

/// Parses a password-manager export from bytes, auto-detecting Bitwarden JSON/CSV or Chrome/Firefox/Safari CSV.
///
/// # Errors
/// Returns [`ImportRefusal`] if the input exceeds 16 MiB, is encrypted Bitwarden JSON, is malformed, or is unrecognized.
pub fn parse_import(bytes: &[u8], file_name: Option<&str>) -> Result<ParsedImport, ImportRefusal> {
    parse_import_reader(io::Cursor::new(bytes), file_name)
}

/// Parses a password-manager export incrementally from a buffered reader within the 16 MiB budget.
///
/// # Errors
/// Returns [`ImportRefusal`] if the stream exceeds 16 MiB, is encrypted Bitwarden JSON, is malformed, or is unrecognized.
pub fn parse_import_reader<R: BufRead>(
    mut reader: R,
    file_name: Option<&str>,
) -> Result<ParsedImport, ImportRefusal> {
    let mut consumed = 0_usize;
    skip_bom(&mut reader, &mut consumed)?;
    let first = peek_first_non_ws(&mut reader, &mut consumed)?;
    match first {
        Some(b'{') => parse_bitwarden_json(reader, consumed, file_name),
        Some(_) => parse_csv_stream(reader, consumed, file_name),
        None => Err(ImportRefusal::UnrecognizedFormat),
    }
}

fn skip_bom<R: BufRead>(reader: &mut R, consumed: &mut usize) -> Result<(), ImportRefusal> {
    let buf = reader
        .fill_buf()
        .map_err(|e| ImportRefusal::Io(e.to_string()))?;
    if buf.starts_with(&[0xEF, 0xBB, 0xBF]) {
        reader.consume(3);
        *consumed += 3;
    }
    Ok(())
}

fn peek_first_non_ws<R: BufRead>(
    reader: &mut R,
    consumed: &mut usize,
) -> Result<Option<u8>, ImportRefusal> {
    loop {
        let buf = reader
            .fill_buf()
            .map_err(|e| ImportRefusal::Io(e.to_string()))?;
        if buf.is_empty() {
            return Ok(None);
        }
        if let Some(pos) = buf.iter().position(|b| !b.is_ascii_whitespace()) {
            let byte = buf[pos];
            if pos > 0 {
                if *consumed + pos > MAX_IMPORT_BYTES {
                    return Err(ImportRefusal::TooLarge);
                }
                reader.consume(pos);
                *consumed += pos;
            }
            return Ok(Some(byte));
        }
        let len = buf.len();
        if *consumed + len > MAX_IMPORT_BYTES {
            return Err(ImportRefusal::TooLarge);
        }
        reader.consume(len);
        *consumed += len;
    }
}

fn label_from_file_name(file_name: Option<&str>, format: ImportFormat) -> String {
    let raw = file_name.unwrap_or_default();
    let candidate: String = raw
        .rsplit(['/', '\\'])
        .find(|part| !part.trim().is_empty())
        .unwrap_or_default()
        .trim()
        .chars()
        .take(MAX_LABEL_CHARS)
        .collect();
    if candidate.is_empty() {
        format.default_label().to_owned()
    } else {
        candidate
    }
}

struct LimitedReader<'a, R> {
    inner: R,
    read: usize,
    limit: usize,
    exceeded: &'a mut bool,
}

impl<R: Read> Read for LimitedReader<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.read > self.limit {
            *self.exceeded = true;
            return Err(io::Error::other("import size budget exceeded"));
        }
        let remaining = self.limit - self.read;
        if remaining == 0 {
            let mut probe = [0_u8; 1];
            let extra = self.inner.read(&mut probe)?;
            if extra > 0 {
                *self.exceeded = true;
                return Err(io::Error::other("import size budget exceeded"));
            }
            return Ok(0);
        }
        let max = remaining.min(buf.len());
        let n = self.inner.read(&mut buf[..max])?;
        self.read += n;
        Ok(n)
    }
}

fn deserialize_opt_secret<'de, D>(deserializer: D) -> Result<Option<Zeroizing<String>>, D::Error>
where
    D: Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer).map(|opt| opt.map(Zeroizing::new))
}

fn deserialize_reprompt<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: Deserializer<'de>,
{
    struct RepromptVisitor;
    impl Visitor<'_> for RepromptVisitor {
        type Value = bool;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a boolean or integer reprompt flag")
        }

        fn visit_bool<E>(self, v: bool) -> Result<bool, E> {
            Ok(v)
        }

        fn visit_i64<E>(self, v: i64) -> Result<bool, E> {
            Ok(v != 0)
        }

        fn visit_u64<E>(self, v: u64) -> Result<bool, E> {
            Ok(v != 0)
        }

        fn visit_none<E>(self) -> Result<bool, E> {
            Ok(false)
        }

        fn visit_unit<E>(self) -> Result<bool, E> {
            Ok(false)
        }
    }
    deserializer.deserialize_any(RepromptVisitor)
}

fn deserialize_opt_bool<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: Deserializer<'de>,
{
    deserialize_reprompt(deserializer)
}

fn deserialize_opt_str_or_int<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    struct StrOrIntVisitor;
    impl Visitor<'_> for StrOrIntVisitor {
        type Value = Option<String>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a string, integer, or null")
        }

        fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
            Ok(Some(v.to_owned()))
        }

        fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
            Ok(Some(v))
        }

        fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> {
            Ok(Some(v.to_string()))
        }

        fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> {
            Ok(Some(v.to_string()))
        }

        fn visit_none<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
    }
    deserializer.deserialize_any(StrOrIntVisitor)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawBwUri {
    uri: Option<String>,
    #[serde(rename = "match")]
    match_mode: Option<u8>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawBwLogin {
    username: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_secret")]
    password: Option<Zeroizing<String>>,
    #[serde(default, deserialize_with = "deserialize_opt_secret")]
    totp: Option<Zeroizing<String>>,
    #[serde(default)]
    uris: Option<Vec<RawBwUri>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawBwCard {
    cardholder_name: Option<String>,
    brand: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_secret")]
    number: Option<Zeroizing<String>>,
    #[serde(default, deserialize_with = "deserialize_opt_str_or_int")]
    exp_month: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_str_or_int")]
    exp_year: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_secret")]
    code: Option<Zeroizing<String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawBwIdentity {
    title: Option<String>,
    first_name: Option<String>,
    middle_name: Option<String>,
    last_name: Option<String>,
    address1: Option<String>,
    address2: Option<String>,
    address3: Option<String>,
    city: Option<String>,
    state: Option<String>,
    postal_code: Option<String>,
    country: Option<String>,
    company: Option<String>,
    email: Option<String>,
    phone: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_secret")]
    ssn: Option<Zeroizing<String>>,
    username: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_secret")]
    passport_number: Option<Zeroizing<String>>,
    #[serde(default, deserialize_with = "deserialize_opt_secret")]
    license_number: Option<Zeroizing<String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawBwField {
    name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_secret")]
    value: Option<Zeroizing<String>>,
    #[serde(rename = "type")]
    field_type: Option<u8>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawBwPasswordHistory {
    last_used_date: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_secret")]
    password: Option<Zeroizing<String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawBwItem {
    #[serde(rename = "type")]
    item_type: Option<u8>,
    #[serde(default, deserialize_with = "deserialize_reprompt")]
    reprompt: bool,
    name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_secret")]
    notes: Option<Zeroizing<String>>,
    #[serde(default, deserialize_with = "deserialize_opt_bool")]
    favorite: bool,
    fields: Option<Vec<RawBwField>>,
    login: Option<RawBwLogin>,
    card: Option<RawBwCard>,
    identity: Option<RawBwIdentity>,
    password_history: Option<Vec<RawBwPasswordHistory>>,
}

enum TopKey {
    Encrypted,
    EncKeyValidation,
    Data,
    Items,
    Other,
}

impl<'de> Deserialize<'de> for TopKey {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct KeyVisitor;
        impl Visitor<'_> for KeyVisitor {
            type Value = TopKey;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a Bitwarden JSON top-level key")
            }

            fn visit_str<E>(self, v: &str) -> Result<TopKey, E> {
                Ok(match v {
                    "encrypted" => TopKey::Encrypted,
                    "encKeyValidation_DO_NOT_VERIFY" => TopKey::EncKeyValidation,
                    "data" => TopKey::Data,
                    "items" => TopKey::Items,
                    _ => TopKey::Other,
                })
            }
        }
        deserializer.deserialize_str(KeyVisitor)
    }
}

struct ItemsSeqSeed<'a> {
    items: &'a mut Vec<ImportedItem>,
    warnings: &'a mut Vec<ImportWarning>,
}

impl<'de> de::DeserializeSeed<'de> for ItemsSeqSeed<'_> {
    type Value = ();

    fn deserialize<D>(self, deserializer: D) -> Result<(), D::Error>
    where
        D: Deserializer<'de>,
    {
        struct SeqVisitor<'a> {
            items: &'a mut Vec<ImportedItem>,
            warnings: &'a mut Vec<ImportWarning>,
        }
        impl<'de> Visitor<'de> for SeqVisitor<'_> {
            type Value = ();

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an array of Bitwarden items")
            }

            fn visit_unit<E>(self) -> Result<(), E> {
                Ok(())
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<(), A::Error>
            where
                A: SeqAccess<'de>,
            {
                let mut index = 0_usize;
                while let Some(raw) = seq.next_element::<RawBwItem>()? {
                    if self.items.len() >= MAX_IMPORT_ITEMS {
                        return Err(de::Error::custom(TOO_MANY_ITEMS_SENTINEL));
                    }
                    if let Some(mapped) = map_bitwarden_item(index, raw, self.warnings) {
                        self.items.push(mapped);
                    }
                    index += 1;
                }
                Ok(())
            }
        }
        deserializer.deserialize_any(SeqVisitor {
            items: self.items,
            warnings: self.warnings,
        })
    }
}

struct TopLevelState {
    encrypted: Option<bool>,
    saw_enc_marker: bool,
    saw_items: bool,
    items: Vec<ImportedItem>,
    warnings: Vec<ImportWarning>,
}

struct TopLevelVisitor;

impl<'de> Visitor<'de> for TopLevelVisitor {
    type Value = TopLevelState;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a Bitwarden JSON export object")
    }

    fn visit_map<A>(self, mut map: A) -> Result<TopLevelState, A::Error>
    where
        A: MapAccess<'de>,
    {
        let mut state = TopLevelState {
            encrypted: None,
            saw_enc_marker: false,
            saw_items: false,
            items: Vec::new(),
            warnings: Vec::new(),
        };
        while let Some(key) = map.next_key::<TopKey>()? {
            match key {
                TopKey::Encrypted => {
                    let val: Option<bool> = map.next_value()?;
                    state.encrypted = val;
                    if val == Some(true) {
                        return Err(de::Error::custom(ENCRYPTED_SENTINEL));
                    }
                }
                TopKey::EncKeyValidation | TopKey::Data => {
                    let _: de::IgnoredAny = map.next_value()?;
                    state.saw_enc_marker = true;
                }
                TopKey::Items => {
                    state.saw_items = true;
                    map.next_value_seed(ItemsSeqSeed {
                        items: &mut state.items,
                        warnings: &mut state.warnings,
                    })?;
                }
                TopKey::Other => {
                    let _: de::IgnoredAny = map.next_value()?;
                }
            }
        }
        Ok(state)
    }
}

fn parse_bitwarden_json<R: BufRead>(
    reader: R,
    already_read: usize,
    file_name: Option<&str>,
) -> Result<ParsedImport, ImportRefusal> {
    let mut exceeded = false;
    let limited = LimitedReader {
        inner: reader,
        read: already_read,
        limit: MAX_IMPORT_BYTES,
        exceeded: &mut exceeded,
    };
    let mut de = serde_json::Deserializer::from_reader(limited);
    let state = match de.deserialize_any(TopLevelVisitor) {
        Ok(state) => state,
        Err(err) => {
            if exceeded {
                return Err(ImportRefusal::TooLarge);
            }
            let msg = err.to_string();
            if msg.contains(ENCRYPTED_SENTINEL) {
                return Err(ImportRefusal::EncryptedBitwardenJson);
            }
            if msg.contains(TOO_MANY_ITEMS_SENTINEL) {
                return Err(ImportRefusal::TooManyItems);
            }
            return Err(ImportRefusal::MalformedJson(format!(
                "invalid JSON at line {}, column {}",
                err.line(),
                err.column()
            )));
        }
    };
    if let Err(err) = de.end() {
        if exceeded {
            return Err(ImportRefusal::TooLarge);
        }
        return Err(ImportRefusal::MalformedJson(format!(
            "trailing JSON data at line {}, column {}",
            err.line(),
            err.column()
        )));
    }
    if state.encrypted == Some(true)
        || (state.encrypted.is_none() && state.saw_enc_marker && !state.saw_items)
    {
        return Err(ImportRefusal::EncryptedBitwardenJson);
    }
    if !state.saw_items && state.encrypted.is_none() {
        return Err(ImportRefusal::UnrecognizedFormat);
    }
    Ok(ParsedImport {
        format: ImportFormat::BitwardenJson,
        arrived_label: label_from_file_name(file_name, ImportFormat::BitwardenJson),
        items: state.items,
        warnings: state.warnings,
    })
}

fn push_plain(
    fields: &mut Vec<ImportedField>,
    warnings: &mut Vec<ImportWarning>,
    item_index: usize,
    title: &str,
    field_key: Option<&str>,
    label: Option<&str>,
    raw: Option<&str>,
) {
    let Some(raw) = raw else {
        return;
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    if is_locker_ciphertext(trimmed) {
        warnings.push(ImportWarning {
            item_index,
            title: title.to_owned(),
            reason: "skipped a plain field containing ciphertext-shaped text".to_owned(),
        });
        return;
    }
    let value = truncate_bytes(trimmed, PLAIN_VALUE_BUDGET_BYTES, || {
        warnings.push(ImportWarning {
            item_index,
            title: title.to_owned(),
            reason: "truncated a plain field to the 16 KiB limit".to_owned(),
        });
    });
    fields.push(ImportedField {
        field_key: field_key.map(str::to_owned),
        label: label.map(|l| truncate_chars(l.trim(), MAX_LABEL_CHARS)),
        kind: "text".to_owned(),
        value: ImportedValue::Plain(value),
        match_mode: None,
    });
}

fn push_sealed(
    fields: &mut Vec<ImportedField>,
    warnings: &mut Vec<ImportWarning>,
    item_index: usize,
    title: &str,
    field_key: Option<&str>,
    label: Option<&str>,
    raw: Option<Zeroizing<String>>,
) {
    let Some(raw) = raw else {
        return;
    };
    if raw.is_empty() || raw.trim().is_empty() {
        return;
    }
    // AEAD framing + base64 adds ~33% overhead; keep plaintext safely under SEALED_VALUE_BUDGET_BYTES.
    let max_plain = (SEALED_VALUE_BUDGET_BYTES * 3 / 4).saturating_sub(128);
    let value = if raw.len() > max_plain {
        warnings.push(ImportWarning {
            item_index,
            title: title.to_owned(),
            reason: "truncated a secret field to fit the sealed size limit".to_owned(),
        });
        let end = floor_char_boundary(&raw, max_plain);
        Zeroizing::new(raw[..end].to_owned())
    } else {
        raw
    };
    fields.push(ImportedField {
        field_key: field_key.map(str::to_owned),
        label: label.map(|l| truncate_chars(l.trim(), MAX_LABEL_CHARS)),
        kind: "sealed".to_owned(),
        value: ImportedValue::Secret(value),
        match_mode: None,
    });
}

fn push_otp(
    fields: &mut Vec<ImportedField>,
    warnings: &mut Vec<ImportWarning>,
    item_index: usize,
    title: &str,
    raw: Option<Zeroizing<String>>,
) {
    let Some(raw) = raw else {
        return;
    };
    if raw.trim().is_empty() {
        return;
    }
    match normalise_totp_seed(&raw) {
        Ok(seed) => {
            fields.push(ImportedField {
                field_key: Some("otp_seed".to_owned()),
                label: None,
                kind: "otp".to_owned(),
                value: ImportedValue::Secret(seed),
                match_mode: None,
            });
        }
        Err(reason) => {
            warnings.push(ImportWarning {
                item_index,
                title: title.to_owned(),
                reason: reason.to_owned(),
            });
        }
    }
}

fn map_bitwarden_item(
    item_index: usize,
    raw: RawBwItem,
    warnings: &mut Vec<ImportWarning>,
) -> Option<ImportedItem> {
    let item_type = match raw.item_type {
        Some(1) => "login",
        Some(2) => "note",
        Some(3) => "card",
        Some(4) => "identity",
        other => {
            warnings.push(ImportWarning {
                item_index,
                title: truncate_chars(raw.name.as_deref().unwrap_or("Untitled").trim(), 80),
                reason: format!(
                    "skipped unsupported Bitwarden item type {}",
                    other.map_or_else(|| "none".to_owned(), |t| t.to_string())
                ),
            });
            return None;
        }
    };

    let mut title = raw
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(String::new, str::to_owned);
    if title.is_empty()
        && let Some(first_uri) = raw
            .login
            .as_ref()
            .and_then(|l| l.uris.as_ref())
            .and_then(|uris| uris.iter().find_map(|u| u.uri.as_deref()))
    {
        title = title_from_url(first_uri);
    }
    if title.is_empty() {
        title = "Untitled".to_owned();
    }
    let title = truncate_chars(&title, MAX_TITLE_CHARS);

    let mut fields = Vec::new();
    let mut password_history = Vec::new();

    match item_type {
        "login" => {
            map_bw_login(
                item_index,
                &title,
                raw.login,
                raw.notes,
                raw.password_history,
                &mut fields,
                &mut password_history,
                warnings,
            );
        }
        "note" => {
            push_sealed(
                &mut fields,
                warnings,
                item_index,
                &title,
                Some("content"),
                None,
                raw.notes,
            );
        }
        "card" => map_bw_card(
            item_index,
            &title,
            raw.card,
            raw.notes,
            &mut fields,
            warnings,
        ),
        "identity" => map_bw_identity(
            item_index,
            &title,
            raw.identity,
            raw.notes,
            &mut fields,
            warnings,
        ),
        _ => {}
    }

    map_bw_custom_fields(item_index, &title, raw.fields, &mut fields, warnings);
    cap_item_arrays(
        item_index,
        &title,
        &mut fields,
        &mut password_history,
        warnings,
    );

    Some(ImportedItem {
        item_type: item_type.to_owned(),
        title,
        favorite: raw.favorite,
        reprompt: raw.reprompt,
        fields,
        password_history,
    })
}

#[allow(clippy::too_many_arguments)]
fn map_bw_login(
    item_index: usize,
    title: &str,
    login: Option<RawBwLogin>,
    notes: Option<Zeroizing<String>>,
    raw_history: Option<Vec<RawBwPasswordHistory>>,
    fields: &mut Vec<ImportedField>,
    password_history: &mut Vec<ImportedPasswordHistory>,
    warnings: &mut Vec<ImportWarning>,
) {
    if let Some(login) = login {
        push_plain(
            fields,
            warnings,
            item_index,
            title,
            Some("username"),
            None,
            login.username.as_deref(),
        );
        push_sealed(
            fields,
            warnings,
            item_index,
            title,
            Some("password"),
            None,
            login.password,
        );
        push_otp(fields, warnings, item_index, title, login.totp);
        for uri_entry in login.uris.into_iter().flatten() {
            let Some(uri) = uri_entry.uri else {
                continue;
            };
            let uri = uri.trim();
            if uri.is_empty() || is_locker_ciphertext(uri) {
                continue;
            }
            let uri_val = truncate_bytes(uri, PLAIN_VALUE_BUDGET_BYTES, || {
                warnings.push(ImportWarning {
                    item_index,
                    title: title.to_owned(),
                    reason: "truncated a URL field to the 16 KiB limit".to_owned(),
                });
            });
            let match_mode =
                resolve_bw_match_mode(item_index, title, &uri_val, uri_entry.match_mode, warnings);
            fields.push(ImportedField {
                field_key: Some("url".to_owned()),
                label: None,
                kind: "url".to_owned(),
                value: ImportedValue::Plain(uri_val),
                match_mode,
            });
        }
    }
    push_sealed(
        fields,
        warnings,
        item_index,
        title,
        Some("notes"),
        None,
        notes,
    );
    for hist in raw_history.into_iter().flatten() {
        let Some(pw) = hist.password else {
            continue;
        };
        if pw.is_empty() {
            continue;
        }
        let last_used_at = hist.last_used_date.as_deref().and_then(normalise_iso_utc);
        password_history.push(ImportedPasswordHistory {
            value: pw,
            last_used_at,
        });
    }
}

fn resolve_bw_match_mode(
    item_index: usize,
    title: &str,
    uri_val: &str,
    mode: Option<u8>,
    warnings: &mut Vec<ImportWarning>,
) -> Option<String> {
    match mode {
        None => None,
        Some(0) => Some("domain".to_owned()),
        Some(1) => Some("host".to_owned()),
        Some(2) => Some("starts_with".to_owned()),
        Some(3) => Some("exact".to_owned()),
        Some(4) => {
            if is_valid_url_regex(uri_val) {
                Some("regex".to_owned())
            } else {
                warnings.push(ImportWarning {
                    item_index,
                    title: title.to_owned(),
                    reason: "invalid URL regular expression; match rule set to never".to_owned(),
                });
                Some("never".to_owned())
            }
        }
        Some(5) => Some("never".to_owned()),
        Some(other) => {
            warnings.push(ImportWarning {
                item_index,
                title: title.to_owned(),
                reason: format!("unknown Bitwarden URI match mode {other}"),
            });
            None
        }
    }
}

fn map_bw_card(
    item_index: usize,
    title: &str,
    card: Option<RawBwCard>,
    notes: Option<Zeroizing<String>>,
    fields: &mut Vec<ImportedField>,
    warnings: &mut Vec<ImportWarning>,
) {
    if let Some(card) = card {
        push_plain(
            fields,
            warnings,
            item_index,
            title,
            Some("cardholder"),
            None,
            card.cardholder_name.as_deref(),
        );
        push_sealed(
            fields,
            warnings,
            item_index,
            title,
            Some("card_number"),
            None,
            card.number,
        );
        let month = card.exp_month.as_deref().map_or("", str::trim);
        let year = card.exp_year.as_deref().map_or("", str::trim);
        if !month.is_empty() || !year.is_empty() {
            let combined = format!("{month}/{year}");
            if let Some(ym) = normalise_date(&combined) {
                fields.push(ImportedField {
                    field_key: Some("expiry".to_owned()),
                    label: None,
                    kind: "date".to_owned(),
                    value: ImportedValue::Plain(ym),
                    match_mode: None,
                });
            } else {
                warnings.push(ImportWarning {
                    item_index,
                    title: title.to_owned(),
                    reason: "skipped unparseable card expiry date".to_owned(),
                });
            }
        }
        push_sealed(
            fields,
            warnings,
            item_index,
            title,
            Some("cvv"),
            None,
            card.code,
        );
        push_plain(
            fields,
            warnings,
            item_index,
            title,
            Some("brand"),
            None,
            card.brand.as_deref(),
        );
    }
    push_sealed(
        fields,
        warnings,
        item_index,
        title,
        Some("notes"),
        None,
        notes,
    );
}

fn map_bw_identity(
    item_index: usize,
    title: &str,
    id: Option<RawBwIdentity>,
    notes: Option<Zeroizing<String>>,
    fields: &mut Vec<ImportedField>,
    warnings: &mut Vec<ImportWarning>,
) {
    if let Some(id) = id {
        for (key, val) in [
            ("honorific", id.title.as_deref()),
            ("first_name", id.first_name.as_deref()),
            ("middle_name", id.middle_name.as_deref()),
            ("last_name", id.last_name.as_deref()),
            ("username", id.username.as_deref()),
            ("company", id.company.as_deref()),
            ("email", id.email.as_deref()),
            ("phone", id.phone.as_deref()),
            ("address", id.address1.as_deref()),
        ] {
            push_plain(fields, warnings, item_index, title, Some(key), None, val);
        }
        let has_addr2 = id.address2.as_deref().is_some_and(|s| !s.trim().is_empty());
        if has_addr2 {
            push_plain(
                fields,
                warnings,
                item_index,
                title,
                Some("address_line_two"),
                None,
                id.address2.as_deref(),
            );
            push_plain(
                fields,
                warnings,
                item_index,
                title,
                None,
                Some("Address line 3"),
                id.address3.as_deref(),
            );
        } else {
            push_plain(
                fields,
                warnings,
                item_index,
                title,
                Some("address_line_two"),
                None,
                id.address3.as_deref(),
            );
        }
        for (key, val) in [
            ("city", id.city.as_deref()),
            ("state", id.state.as_deref()),
            ("postal_code", id.postal_code.as_deref()),
            ("country", id.country.as_deref()),
        ] {
            push_plain(fields, warnings, item_index, title, Some(key), None, val);
        }
        push_sealed(
            fields,
            warnings,
            item_index,
            title,
            Some("national_id"),
            None,
            id.ssn,
        );
        push_sealed(
            fields,
            warnings,
            item_index,
            title,
            Some("passport_number"),
            None,
            id.passport_number,
        );
        push_sealed(
            fields,
            warnings,
            item_index,
            title,
            Some("licence_number"),
            None,
            id.license_number,
        );
    }
    push_sealed(
        fields,
        warnings,
        item_index,
        title,
        Some("notes"),
        None,
        notes,
    );
}

fn map_bw_custom_fields(
    item_index: usize,
    title: &str,
    raw_fields: Option<Vec<RawBwField>>,
    fields: &mut Vec<ImportedField>,
    warnings: &mut Vec<ImportWarning>,
) {
    for custom in raw_fields.into_iter().flatten() {
        let label = custom
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Custom field");
        let Some(val) = custom.value else {
            continue;
        };
        if val.trim().is_empty() {
            continue;
        }
        if custom.field_type == Some(1) {
            push_sealed(
                fields,
                warnings,
                item_index,
                title,
                None,
                Some(label),
                Some(val),
            );
        } else {
            push_plain(
                fields,
                warnings,
                item_index,
                title,
                None,
                Some(label),
                Some(&val),
            );
        }
    }
}

fn cap_item_arrays(
    item_index: usize,
    title: &str,
    fields: &mut Vec<ImportedField>,
    password_history: &mut Vec<ImportedPasswordHistory>,
    warnings: &mut Vec<ImportWarning>,
) {
    if fields.len() > MAX_FIELDS_PER_ITEM {
        fields.truncate(MAX_FIELDS_PER_ITEM);
        warnings.push(ImportWarning {
            item_index,
            title: title.to_owned(),
            reason: format!("truncated fields to {MAX_FIELDS_PER_ITEM} items"),
        });
    }
    if password_history.len() > MAX_HISTORY_PER_ITEM {
        password_history.truncate(MAX_HISTORY_PER_ITEM);
        warnings.push(ImportWarning {
            item_index,
            title: title.to_owned(),
            reason: format!("truncated password history to {MAX_HISTORY_PER_ITEM} entries"),
        });
    }
}

#[allow(clippy::too_many_lines)]
fn read_next_csv_record<R: BufRead>(
    reader: &mut R,
    consumed: &mut usize,
    record_buf: &mut Zeroizing<String>,
) -> Result<bool, ImportRefusal> {
    record_buf.clear();
    let mut at_cell_start = true;
    let mut in_quotes = false;
    let mut raw_bytes = Zeroizing::new(Vec::<u8>::new());

    loop {
        let buf = reader
            .fill_buf()
            .map_err(|e| ImportRefusal::Io(e.to_string()))?;
        if buf.is_empty() {
            break;
        }
        let mut take = 0_usize;
        let mut done = false;
        while take < buf.len() {
            let b = buf[take];
            take += 1;
            if in_quotes {
                if b == b'"' {
                    let next_is_quote = if take < buf.len() {
                        Some(buf[take] == b'"')
                    } else {
                        None
                    };
                    match next_is_quote {
                        Some(true) => {
                            take += 1;
                            if *consumed + take > MAX_IMPORT_BYTES {
                                return Err(ImportRefusal::TooLarge);
                            }
                            if raw_bytes.len() + 2 > MAX_CSV_RECORD_BYTES {
                                return Err(ImportRefusal::MalformedCsv(
                                    "a single CSV record exceeds the size limit".to_owned(),
                                ));
                            }
                            raw_bytes.extend_from_slice(b"\"\"");
                            continue;
                        }
                        Some(false) => {
                            in_quotes = false;
                        }
                        None => {
                            // Need to inspect the next buffer boundary to distinguish `""` from closing `"`.
                            raw_bytes.push(b);
                            *consumed += take;
                            if *consumed > MAX_IMPORT_BYTES {
                                return Err(ImportRefusal::TooLarge);
                            }
                            reader.consume(take);
                            let next_buf = reader
                                .fill_buf()
                                .map_err(|e| ImportRefusal::Io(e.to_string()))?;
                            if next_buf.first() == Some(&b'"') {
                                raw_bytes.push(b'"');
                                *consumed += 1;
                                if *consumed > MAX_IMPORT_BYTES {
                                    return Err(ImportRefusal::TooLarge);
                                }
                                reader.consume(1);
                            } else {
                                in_quotes = false;
                            }
                            take = 0;
                            break;
                        }
                    }
                }
            } else {
                match b {
                    b'"' if at_cell_start => {
                        in_quotes = true;
                        at_cell_start = false;
                    }
                    b',' => {
                        at_cell_start = true;
                    }
                    b'\n' => {
                        done = true;
                        break;
                    }
                    b'\r' => {}
                    _ => {
                        at_cell_start = false;
                    }
                }
            }
            if raw_bytes.len() + 1 > MAX_CSV_RECORD_BYTES {
                return Err(ImportRefusal::MalformedCsv(
                    "a single CSV record exceeds the size limit".to_owned(),
                ));
            }
            raw_bytes.push(b);
        }

        if take > 0 {
            *consumed += take;
            if *consumed > MAX_IMPORT_BYTES {
                return Err(ImportRefusal::TooLarge);
            }
            reader.consume(take);
        }
        if done {
            break;
        }
    }

    if raw_bytes.is_empty() {
        return Ok(false);
    }
    let text = std::str::from_utf8(&raw_bytes).map_err(|_| ImportRefusal::InvalidUtf8)?;
    record_buf.push_str(text);
    Ok(true)
}

fn parse_csv_stream<R: BufRead>(
    mut reader: R,
    mut consumed: usize,
    file_name: Option<&str>,
) -> Result<ParsedImport, ImportRefusal> {
    let mut record_buf = Zeroizing::new(String::new());
    let headers = loop {
        if !read_next_csv_record(&mut reader, &mut consumed, &mut record_buf)? {
            return Err(ImportRefusal::UnrecognizedFormat);
        }
        let mut parsed = csv_reader::csv_rows(&record_buf);
        if parsed.is_empty() {
            continue;
        }
        let row = parsed.remove(0);
        if row.iter().all(|c| c.trim().is_empty()) {
            continue;
        }
        break row;
    };

    let mut cols: HashMap<String, usize> = HashMap::new();
    for (idx, h) in headers.iter().enumerate() {
        let key = h.trim().trim_start_matches('\u{FEFF}').to_ascii_lowercase();
        cols.entry(key).or_insert(idx);
    }

    let format = detect_csv_format(&cols).ok_or(ImportRefusal::UnrecognizedFormat)?;
    let mut items = Vec::new();
    let mut warnings = Vec::new();
    let mut row_idx = 0_usize;

    while read_next_csv_record(&mut reader, &mut consumed, &mut record_buf)? {
        let mut parsed = csv_reader::csv_rows(&record_buf);
        let Some(mut cells) = parsed.pop() else {
            continue;
        };
        if cells.iter().all(|c| c.trim().is_empty()) {
            continue;
        }
        if items.len() >= MAX_IMPORT_ITEMS {
            return Err(ImportRefusal::TooManyItems);
        }
        let mapped = match format {
            ImportFormat::BitwardenCsv => {
                map_bitwarden_csv_row(row_idx, &cols, &mut cells, &mut warnings)
            }
            ImportFormat::ChromeCsv => {
                map_chrome_csv_row(row_idx, &cols, &mut cells, &mut warnings)
            }
            ImportFormat::FirefoxCsv => {
                map_firefox_csv_row(row_idx, &cols, &mut cells, &mut warnings)
            }
            ImportFormat::SafariCsv => {
                map_safari_csv_row(row_idx, &cols, &mut cells, &mut warnings)
            }
            ImportFormat::BitwardenJson => unreachable!(),
        };
        for mut cell in cells {
            cell.zeroize();
        }
        if let Some(item) = mapped {
            items.push(item);
        }
        row_idx += 1;
    }

    Ok(ParsedImport {
        format,
        arrived_label: label_from_file_name(file_name, format),
        items,
        warnings,
    })
}

fn detect_csv_format(cols: &HashMap<String, usize>) -> Option<ImportFormat> {
    if cols.contains_key("type")
        && (cols.contains_key("login_username")
            || cols.contains_key("login_password")
            || cols.contains_key("login_uri")
            || cols.contains_key("login_totp")
            || (cols.contains_key("name")
                && cols.contains_key("notes")
                && cols.contains_key("fields")))
    {
        return Some(ImportFormat::BitwardenCsv);
    }
    if cols.contains_key("title")
        && cols.contains_key("url")
        && cols.contains_key("username")
        && cols.contains_key("password")
    {
        return Some(ImportFormat::SafariCsv);
    }
    if cols.contains_key("name")
        && cols.contains_key("url")
        && cols.contains_key("username")
        && cols.contains_key("password")
    {
        return Some(ImportFormat::ChromeCsv);
    }
    if cols.contains_key("url") && cols.contains_key("username") && cols.contains_key("password") {
        return Some(ImportFormat::FirefoxCsv);
    }
    None
}

fn take_plain_cell(cells: &mut [String], cols: &HashMap<String, usize>, name: &str) -> String {
    cols.get(name)
        .and_then(|&idx| cells.get_mut(idx))
        .map(std::mem::take)
        .unwrap_or_default()
}

fn take_secret_cell(
    cells: &mut [String],
    cols: &HashMap<String, usize>,
    name: &str,
) -> Option<Zeroizing<String>> {
    let val = cols
        .get(name)
        .and_then(|&idx| cells.get_mut(idx))
        .map(std::mem::take)?;
    if val.is_empty() {
        None
    } else {
        Some(Zeroizing::new(val))
    }
}

fn is_truthy(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed == "1" || trimmed.eq_ignore_ascii_case("true")
}

#[allow(clippy::too_many_lines)]
fn map_bitwarden_csv_row(
    item_index: usize,
    cols: &HashMap<String, usize>,
    cells: &mut [String],
    warnings: &mut Vec<ImportWarning>,
) -> Option<ImportedItem> {
    let raw_type = take_plain_cell(cells, cols, "type");
    let item_type = match raw_type.trim().to_ascii_lowercase().as_str() {
        "login" | "" => "login",
        "note" => "note",
        other => {
            warnings.push(ImportWarning {
                item_index,
                title: truncate_chars(take_plain_cell(cells, cols, "name").trim(), 80),
                reason: format!("skipped unsupported Bitwarden CSV type `{other}`"),
            });
            return None;
        }
    };
    let favorite = is_truthy(&take_plain_cell(cells, cols, "favorite"));
    let reprompt = is_truthy(&take_plain_cell(cells, cols, "reprompt"));
    let raw_name = take_plain_cell(cells, cols, "name");
    let notes = take_secret_cell(cells, cols, "notes");
    let raw_fields = take_secret_cell(cells, cols, "fields");
    let login_uri = take_plain_cell(cells, cols, "login_uri");
    let login_username = take_plain_cell(cells, cols, "login_username");
    let login_password = take_secret_cell(cells, cols, "login_password");
    let login_totp = take_secret_cell(cells, cols, "login_totp");

    let mut title = raw_name.trim().to_owned();
    if title.is_empty() && !login_uri.trim().is_empty() {
        title = title_from_url(&login_uri);
    }
    if title.is_empty() {
        title = "Untitled".to_owned();
    }
    let title = truncate_chars(&title, MAX_TITLE_CHARS);

    let mut fields = Vec::new();
    if item_type == "note" {
        push_sealed(
            &mut fields,
            warnings,
            item_index,
            &title,
            Some("content"),
            None,
            notes,
        );
    } else {
        push_plain(
            &mut fields,
            warnings,
            item_index,
            &title,
            Some("username"),
            None,
            Some(&login_username),
        );
        push_sealed(
            &mut fields,
            warnings,
            item_index,
            &title,
            Some("password"),
            None,
            login_password,
        );
        push_otp(&mut fields, warnings, item_index, &title, login_totp);
        for uri in login_uri.lines().map(str::trim).filter(|u| !u.is_empty()) {
            if is_locker_ciphertext(uri) {
                continue;
            }
            let uri_val = truncate_bytes(uri, PLAIN_VALUE_BUDGET_BYTES, || {
                warnings.push(ImportWarning {
                    item_index,
                    title: title.clone(),
                    reason: "truncated a URL field to the 16 KiB limit".to_owned(),
                });
            });
            fields.push(ImportedField {
                field_key: Some("url".to_owned()),
                label: None,
                kind: "url".to_owned(),
                value: ImportedValue::Plain(uri_val),
                match_mode: None,
            });
        }
        push_sealed(
            &mut fields,
            warnings,
            item_index,
            &title,
            Some("notes"),
            None,
            notes,
        );
    }

    if let Some(custom_block) = raw_fields {
        for line in custom_block.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let (label, val) = match trimmed.split_once(": ") {
                Some((k, v)) => (k.trim(), v.trim()),
                None => match trimmed.split_once(':') {
                    Some((k, v)) => (k.trim(), v.trim()),
                    None => ("Custom field", trimmed),
                },
            };
            if val.is_empty() {
                continue;
            }
            let label = if label.is_empty() {
                "Custom field"
            } else {
                label
            };
            push_sealed(
                &mut fields,
                warnings,
                item_index,
                &title,
                None,
                Some(label),
                Some(Zeroizing::new(val.to_owned())),
            );
        }
    }

    let mut history = Vec::new();
    cap_item_arrays(item_index, &title, &mut fields, &mut history, warnings);

    Some(ImportedItem {
        item_type: item_type.to_owned(),
        title,
        favorite,
        reprompt,
        fields,
        password_history: history,
    })
}

fn map_chrome_csv_row(
    item_index: usize,
    cols: &HashMap<String, usize>,
    cells: &mut [String],
    warnings: &mut Vec<ImportWarning>,
) -> Option<ImportedItem> {
    let raw_name = take_plain_cell(cells, cols, "name");
    let url = take_plain_cell(cells, cols, "url");
    let username = take_plain_cell(cells, cols, "username");
    let password = take_secret_cell(cells, cols, "password");
    let note =
        take_secret_cell(cells, cols, "note").or_else(|| take_secret_cell(cells, cols, "notes"));
    build_browser_login(
        item_index, &raw_name, &url, &username, password, note, None, warnings,
    )
}

fn map_firefox_csv_row(
    item_index: usize,
    cols: &HashMap<String, usize>,
    cells: &mut [String],
    warnings: &mut Vec<ImportWarning>,
) -> Option<ImportedItem> {
    let url = take_plain_cell(cells, cols, "url");
    let username = take_plain_cell(cells, cols, "username");
    let password = take_secret_cell(cells, cols, "password");
    build_browser_login(
        item_index, "", &url, &username, password, None, None, warnings,
    )
}

fn map_safari_csv_row(
    item_index: usize,
    cols: &HashMap<String, usize>,
    cells: &mut [String],
    warnings: &mut Vec<ImportWarning>,
) -> Option<ImportedItem> {
    let raw_title = take_plain_cell(cells, cols, "title");
    let url = take_plain_cell(cells, cols, "url");
    let username = take_plain_cell(cells, cols, "username");
    let password = take_secret_cell(cells, cols, "password");
    let notes = take_secret_cell(cells, cols, "notes");
    let otp = take_secret_cell(cells, cols, "otpauth");
    build_browser_login(
        item_index, &raw_title, &url, &username, password, notes, otp, warnings,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_browser_login(
    item_index: usize,
    raw_name: &str,
    url: &str,
    username: &str,
    password: Option<Zeroizing<String>>,
    notes: Option<Zeroizing<String>>,
    otp: Option<Zeroizing<String>>,
    warnings: &mut Vec<ImportWarning>,
) -> Option<ImportedItem> {
    if url.trim().is_empty()
        && username.trim().is_empty()
        && password.as_deref().is_none_or(|p| p.trim().is_empty())
        && notes.as_deref().is_none_or(|n| n.trim().is_empty())
        && otp.as_deref().is_none_or(|o| o.trim().is_empty())
    {
        return None;
    }

    let mut title = raw_name.trim().to_owned();
    if title.is_empty() && !url.trim().is_empty() {
        title = title_from_url(url);
    }
    if title.is_empty() {
        title = "Untitled".to_owned();
    }
    let title = truncate_chars(&title, MAX_TITLE_CHARS);

    let mut fields = Vec::new();
    push_plain(
        &mut fields,
        warnings,
        item_index,
        &title,
        Some("username"),
        None,
        Some(username),
    );
    push_sealed(
        &mut fields,
        warnings,
        item_index,
        &title,
        Some("password"),
        None,
        password,
    );
    push_otp(&mut fields, warnings, item_index, &title, otp);

    let url_trimmed = url.trim();
    if !url_trimmed.is_empty() && !is_locker_ciphertext(url_trimmed) {
        let url_val = truncate_bytes(url_trimmed, PLAIN_VALUE_BUDGET_BYTES, || {
            warnings.push(ImportWarning {
                item_index,
                title: title.clone(),
                reason: "truncated a URL field to the 16 KiB limit".to_owned(),
            });
        });
        fields.push(ImportedField {
            field_key: Some("url".to_owned()),
            label: None,
            kind: "url".to_owned(),
            value: ImportedValue::Plain(url_val),
            match_mode: None,
        });
    }
    push_sealed(
        &mut fields,
        warnings,
        item_index,
        &title,
        Some("notes"),
        None,
        notes,
    );

    let mut history = Vec::new();
    cap_item_arrays(item_index, &title, &mut fields, &mut history, warnings);

    Some(ImportedItem {
        item_type: "login".to_owned(),
        title,
        favorite: false,
        reprompt: false,
        fields,
        password_history: history,
    })
}

fn title_from_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(pkg) = trimmed
        .strip_prefix("androidapp://")
        .or_else(|| trimmed.strip_prefix("ANDROIDAPP://"))
    {
        return pkg
            .split(['/', '?', '#'])
            .next()
            .unwrap_or(trimmed)
            .to_owned();
    }
    let after_scheme = trimmed.split_once("://").map_or(trimmed, |(_, rest)| rest);
    let authority = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or(trimmed);
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host_no_port = if host.starts_with('[') {
        host
    } else {
        host.split_once(':').map_or(host, |(h, _)| h)
    };
    if host_no_port.is_empty() {
        trimmed.to_owned()
    } else {
        host_no_port.to_owned()
    }
}

fn normalise_iso_utc(raw: &str) -> Option<String> {
    let ts: jiff::Timestamp = raw.trim().parse().ok()?;
    let ms = ts.as_millisecond();
    (ms >= 0).then(|| format_iso_ms(ms))
}

fn normalise_totp_seed(entry: &str) -> Result<Zeroizing<String>, &'static str> {
    const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let trimmed = entry.trim();
    let secret = if trimmed.len() >= 10
        && trimmed.is_char_boundary(10)
        && trimmed[..10].eq_ignore_ascii_case("otpauth://")
    {
        let (kind, after) = trimmed[10..]
            .split_once('/')
            .ok_or("skipped invalid one-time-code link")?;
        if kind.eq_ignore_ascii_case("hotp") {
            return Err("skipped counter-based one-time-code link");
        }
        if !kind.eq_ignore_ascii_case("totp") {
            return Err("skipped unsupported one-time-code link");
        }
        let query = after.split_once('?').map_or("", |(_, q)| q);
        let mut found_secret: Option<Zeroizing<String>> = None;
        for pair in query.split('&') {
            let (key, val) = pair.split_once('=').unwrap_or((pair, ""));
            let decoded = percent_decode(val).ok_or("skipped malformed one-time-code link")?;
            match key.to_ascii_lowercase().as_str() {
                "secret" => found_secret = Some(decoded),
                "algorithm" if !decoded.eq_ignore_ascii_case("SHA1") => {
                    return Err("skipped unsupported one-time-code algorithm");
                }
                "digits" if decoded.as_str() != "6" => {
                    return Err("skipped unsupported one-time-code digit count");
                }
                "period" if decoded.as_str() != "30" => {
                    return Err("skipped unsupported one-time-code period");
                }
                _ => {}
            }
        }
        found_secret
            .filter(|s| !s.is_empty())
            .ok_or("skipped one-time-code link without a secret")?
    } else {
        Zeroizing::new(trimmed.to_owned())
    };

    let mut bits = 0_u32;
    let mut value = 0_u32;
    let mut byte_count = 0_usize;
    let mut normalised = Zeroizing::new(String::with_capacity(secret.len()));
    for ch in secret.chars() {
        if ch.is_whitespace() || ch == '=' || ch == '-' {
            continue;
        }
        let upper = ch.to_ascii_uppercase();
        let idx = ALPHABET
            .iter()
            .position(|known| *known as char == upper)
            .ok_or("skipped invalid one-time-code seed")?;
        value =
            (value << 5) | u32::try_from(idx).map_err(|_| "skipped invalid one-time-code seed")?;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            byte_count += 1;
        }
        normalised.push(upper);
    }
    if byte_count == 0 || normalised.is_empty() {
        return Err("skipped invalid one-time-code seed");
    }
    Ok(normalised)
}

fn percent_decode(value: &str) -> Option<Zeroizing<String>> {
    let bytes = value.as_bytes();
    let mut out = Zeroizing::new(Vec::with_capacity(bytes.len()));
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hex = value.get(at + 1..at + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    match String::from_utf8(std::mem::take(&mut *out)) {
        Ok(s) => Some(Zeroizing::new(s)),
        Err(err) => {
            let mut bad = err.into_bytes();
            bad.zeroize();
            None
        }
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

fn floor_char_boundary(s: &str, max_bytes: usize) -> usize {
    if s.len() <= max_bytes {
        return s.len();
    }
    let mut idx = max_bytes;
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn truncate_bytes(text: &str, max_bytes: usize, on_truncate: impl FnOnce()) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    on_truncate();
    let end = floor_char_boundary(text, max_bytes);
    text[..end].to_owned()
}
