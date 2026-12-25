//! Built-in keys, kinds and multiplicity come from the same seed the vault enforces.
//! Presentation and alias ownership are Locker policy.

use crate::lookups::{FieldKey, LockerType, locker_fields};

pub const ITEM_TYPES: [&str; LockerType::ALL.len()] = LockerType::CODES;

/// The vault's placeholder. Round-tripped in a field's `value`, it means **leave the secret
/// alone**, which is what lets an edit form exist without ever holding the secret (#293).
pub const SEALED_PLACEHOLDER: &str = "«sealed»";

macro_rules! field_choices {
    ($($emit:tt)+) => {
        $($emit)+! {
            ["text", "sealed", "url", "date", "otp", "file"],
            ["domain", "host", "starts_with", "exact", "regex", "never"]
        }
    };
}
pub(super) use field_choices;

macro_rules! allowed {
    ($kinds:expr, $modes:expr) => {
        pub const FIELD_KINDS: [&str; $kinds.len()] = $kinds;
        pub const URL_MATCH_MODES: [&str; $modes.len()] = $modes;
    };
}
field_choices!(allowed);

/// Whether a kind keeps its value sealed under `K`: the ones the file gives `value_sealed` and
/// `key_id` (a one-time-code seed and a sealed file's name and media type included).
#[must_use]
pub fn is_sealed_kind(kind: &str) -> bool {
    matches!(kind, "sealed" | "otp" | "file")
}

/// One built-in field of a type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltIn {
    /// The stable key (`password`).
    pub key: &'static str,
    /// The section the screen files it under; empty for the six original types' own fields.
    pub section: &'static str,
    /// The default label.
    pub label: &'static str,
    /// The field's kind.
    pub kind: &'static str,
    /// One per item (a login's `password`), so its row's id is [`field_id_of`] and a second is
    /// the file's refusal (`locker_item_field_single`).
    pub single: bool,
    /// An alias: the value is held by one item vault-wide (`locker_item_field_claimed`).
    pub claimed: bool,
}

fn presentation(item: LockerType, key: FieldKey) -> (&'static str, &'static str) {
    use FieldKey::*;
    match key {
        AccountHolder => ("Account", "Account holder"),
        AccountNumber => ("Account", "Account number"),
        AccountType => ("Account", "Account type"),
        Address => ("", "Address"),
        AddressLineTwo => ("", "Address line 2"),
        AdminPassword => ("", "Admin password"),
        AdminUsername => ("", "Admin username"),
        Alias => ("", "Alias"),
        ApiKeyId => ("Credential", "Key id"),
        Bank => ("Bank", "Bank"),
        Bic => ("Bank", "BIC or SWIFT"),
        BillingAddress => ("", "Billing address"),
        BranchAddress => ("Bank", "Branch address"),
        BranchPhone => ("Bank", "Branch phone"),
        Brand => ("", "Brand"),
        CardNumber => ("", "Card number"),
        Cardholder => ("", "Cardholder"),
        City => ("", "City"),
        Classes => ("Licence", "Classes"),
        Company => ("", "Company"),
        Content => ("", "Content"),
        Country => ("", "Country"),
        Cvv => ("", "CVV"),
        DateOfBirth => match item {
            LockerType::Identity => ("", "Date of birth"),
            _ => ("Holder", "Date of birth"),
        },
        Email => ("", "Email"),
        Endpoint => ("Service", "Endpoint"),
        Environment => ("Service", "Environment"),
        Expires => match item {
            LockerType::ApiCredential => ("Service", "Expires"),
            LockerType::DrivingLicence | LockerType::SoftwareLicence => ("Licence", "Expires"),
            LockerType::Membership => ("Membership", "Expires"),
            _ => ("Document", "Expires"),
        },
        Expiry => ("", "Expiry"),
        Fingerprint => ("Key", "Fingerprint"),
        FirstName => ("", "First name"),
        FullName => match item {
            LockerType::Identity => ("", "Full name"),
            _ => ("Holder", "Full name"),
        },
        Honorific => ("", "Title"),
        Host => ("Host", "Host"),
        Iban => ("Account", "IBAN"),
        Issued => match item {
            LockerType::DrivingLicence => ("Licence", "Issued"),
            _ => ("Document", "Issued"),
        },
        IssuedBy => ("Document", "Issued by"),
        IssuingAuthority => ("Licence", "Issuing authority"),
        IssuingBank => ("", "Issuing bank"),
        KeyPassphrase => ("Key", "Key passphrase"),
        LastName => ("", "Last name"),
        LicenceKey => ("Licence", "Licence key"),
        LicenceNumber => match item {
            LockerType::DrivingLicence => ("Licence", "Licence number"),
            _ => ("", "Licence number"),
        },
        MemberNumber => ("Membership", "Member number"),
        MemberSince => ("Membership", "Member since"),
        MiddleName => ("", "Middle name"),
        NationalId => ("", "National ID"),
        Nationality => ("Holder", "Nationality"),
        Network => match item {
            LockerType::CryptoWallet => ("Wallet", "Network"),
            _ => ("", "Network"),
        },
        Notes => ("", "Notes"),
        OrderReference => ("Purchase", "Order reference"),
        Organisation => ("Membership", "Organisation"),
        OtpSeed => ("", "One-time code"),
        PassportNumber => match item {
            LockerType::Passport => ("Document", "Passport number"),
            _ => ("", "Passport number"),
        },
        Password => ("", "Password"),
        Phone => ("", "Phone"),
        Pin => match item {
            LockerType::BankAccount => ("Account", "PIN"),
            LockerType::Membership => ("Access", "PIN"),
            _ => ("", "PIN"),
        },
        PlaceOfIssue => ("Document", "Place of issue"),
        PostalCode => ("", "Postal code"),
        PrivateKey => match item {
            LockerType::CryptoWallet => ("Keys", "Private key"),
            _ => ("Key", "Private key"),
        },
        Product => ("Product", "Product"),
        PublicAddress => ("Wallet", "Public address"),
        PublicKey => ("Key", "Public key"),
        Purchased => ("Purchase", "Purchased"),
        RecoveryCodes => ("", "Recovery codes"),
        RecoveryPhrase => ("Recovery", "Recovery phrase"),
        Reference => ("Document", "Reference"),
        RegisteredTo => ("Licence", "Registered to"),
        RoutingNumber => ("Account", "Routing number"),
        Secret => ("Credential", "Secret"),
        Security => ("", "Security"),
        SortCode => ("Account", "Sort code or routing number"),
        State => ("", "State or province"),
        Tier => ("Membership", "Tier"),
        Url => ("", "Address"),
        User => ("Host", "User"),
        Username => ("", "Username"),
        ValidFrom => ("", "Valid from"),
        Version => ("Product", "Version"),
        WalletPassphrase => ("Keys", "Wallet passphrase"),
        WalletSoftware => ("Wallet", "Wallet software"),
    }
}

fn fields(item: LockerType) -> impl Iterator<Item = BuiltIn> {
    locker_fields(item).iter().map(move |&(key, kind, single)| {
        let (section, label) = presentation(item, key);
        BuiltIn {
            key: key.as_str(),
            section,
            label,
            kind,
            single,
            claimed: key == FieldKey::Alias,
        }
    })
}

fn all_fields() -> impl Iterator<Item = BuiltIn> {
    LockerType::ALL.into_iter().flat_map(fields)
}

#[must_use]
pub fn built_ins(item_type: &str) -> Vec<BuiltIn> {
    LockerType::parse(item_type)
        .into_iter()
        .flat_map(fields)
        .collect()
}

/// The built-in field `key` of `item_type`.
#[must_use]
pub fn built_in(item_type: &str, key: &str) -> Option<BuiltIn> {
    fields(LockerType::parse(item_type)?).find(|field| field.key == key)
}

/// Where a built-in field sits in its type's template: its row's `position`.
#[must_use]
pub fn position_of(item_type: &str, key: &str) -> f64 {
    built_ins(item_type)
        .iter()
        .position(|field| field.key == key)
        .map_or(0.0, |at| at as f64)
}

/// The id of a single-instance built-in field's row, deterministically derived from
/// `<item id>:<field key>` into a canonical UUID string so it round-trips identically through
/// 16-byte `BLOB` storage and the core can seal against it before the row exists (a sealed
/// value's additional data binds it to this id).
#[must_use]
pub fn field_id_of(item_id: &str, field_key: &str) -> String {
    let raw = format!("{item_id}:{field_key}");
    let bytes = crate::id::parse_id_bytes(&raw).expect("non-empty derived field id");
    crate::id::format_id_bytes(&bytes).expect("16-byte derived field id")
}

/// Whether `id` has the shape of a single-instance built-in's derived id (`<anything>:<key>` for a
/// single key of any type): such an id belongs to that item's built-in field, never to a custom one.
#[must_use]
pub fn is_derived_field_id(id: &str) -> bool {
    id.rsplit_once(':')
        .is_some_and(|(_, key)| all_fields().any(|field| field.single && field.key == key))
}

/// Whether `id` matches the derived UUID of any single-instance built-in field of `item_id`.
#[must_use]
pub fn is_derived_field_id_for(item_id: &str, id: &str) -> bool {
    all_fields().any(|field| field.single && field_id_of(item_id, field.key) == id)
}

/// Whether `id` is the derived id of a single-instance built-in field of ANY Locker item the vault
/// holds: such an id is that item's built-in field's, so no other item's custom field may take it.
/// A minted id (version 7) is never a derived one (version 8), so only other ids read the items.
///
/// # Errors
/// A database error reading the items.
pub fn is_derived_field_id_of_any_item(
    connection: &rusqlite::Connection,
    id: &str,
) -> crate::error::Result<bool> {
    if crate::model::is_minted_id(id) {
        return Ok(false);
    }
    let mut statement = connection.prepare_cached("SELECT id FROM locker_item")?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let item = crate::id::get_id(row, 0)?;
        if is_derived_field_id_for(&item, id) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Every built-in key that holds a secret (`sealed`, `otp` or `file`) in any type, each once.
#[must_use]
pub fn secret_keys() -> Vec<&'static str> {
    let mut keys: Vec<&'static str> = all_fields()
        .filter(|field| is_sealed_kind(field.kind))
        .map(|field| field.key)
        .collect();
    keys.sort_unstable();
    keys.dedup();
    keys
}

/// The type's secret built-in keys, in template order.
#[must_use]
pub fn secret_keys_of(item_type: &str) -> Vec<&'static str> {
    built_ins(item_type)
        .into_iter()
        .filter(|field| is_sealed_kind(field.kind))
        .map(|field| field.key)
        .collect()
}

/// Whether a built-in key's date is a month ([`normalise_date`] normalises it to `YYYY-MM`).
#[must_use]
pub fn is_month_key(item_type: &str, key: &str) -> bool {
    item_type == "card" && matches!(key, "expiry" | "valid_from")
}

fn last_day(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        _ => 28,
    }
}

/// Resolve a `YYYY-MM` month string into `(year, month, last_day_of_month)` for alerts.
#[must_use]
pub fn month_last_day(ym: &str) -> Option<(i32, u32, u32)> {
    let (y, m) = ym.split_once('-')?;
    if y.len() != 4
        || m.len() != 2
        || !y.bytes().all(|b| b.is_ascii_digit())
        || !m.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let year: i32 = y.parse().ok()?;
    let month: u32 = m.parse().ok()?;
    (1..=12)
        .contains(&month)
        .then(|| (year, month, last_day(year, month)))
}

/// A card's expiry as `YYYY-MM` without an invented day: `MM/YY`, `MM/YYYY` (a space or hyphen may
/// stand for the slash), `YYYY-MM` or `YYYY-MM-DD`, all normalise to `YYYY-MM`.
/// `None` for anything it cannot read.
#[must_use]
pub fn normalise_date(value: &str) -> Option<String> {
    let cleaned: String = value.chars().filter(|c| !c.is_whitespace()).collect();
    let parts: Vec<&str> = cleaned.split(['/', '-']).collect();
    let number = |text: &str| -> Option<i32> {
        (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
            .then(|| text.parse().ok())
            .flatten()
    };
    let (year, month) = match parts.as_slice() {
        [y, m, d] if y.len() == 4 && number(d).is_some() => (number(y)?, number(m)?),
        [y, m] if y.len() == 4 => (number(y)?, number(m)?),
        [m, y] if m.len() <= 2 && (y.len() == 2 || y.len() == 4) => {
            let year = number(y)?;
            (if y.len() == 2 { 2000 + year } else { year }, number(m)?)
        }
        _ => return None,
    };
    let month = u32::try_from(month).ok().filter(|m| (1..=12).contains(m))?;
    Some(format!("{year:04}-{month:02}"))
}

/// A stored expiry date as the card shows it, `MM/YY`.
#[must_use]
pub fn expiry_display(date: &str) -> Option<String> {
    let (year, rest) = date.split_once('-')?;
    let month = rest.get(..2)?;
    Some(format!("{month}/{}", year.get(2..4)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_type_has_stable_unique_keys_of_a_known_kind() {
        for item_type in ITEM_TYPES {
            let fields = built_ins(item_type);
            assert!(!fields.is_empty(), "{item_type} has no fields");
            let mut seen = std::collections::BTreeSet::new();
            for field in &fields {
                assert!(
                    seen.insert(field.key),
                    "{item_type} names `{}` twice",
                    field.key
                );
                assert!(FIELD_KINDS.contains(&field.kind), "{}", field.key);
                assert!(
                    field
                        .key
                        .bytes()
                        .all(|byte| byte.is_ascii_lowercase() || byte == b'_'),
                    "`{}` is not a stable key",
                    field.key
                );
                // The file's CHECKs: a claimed field is text; a single one needs its key.
                assert!(!field.claimed || field.kind == "text", "{}", field.key);
            }
        }
        assert!(built_ins("quantum_key").is_empty());
    }

    #[test]
    fn a_key_means_one_kind_wherever_it_is_used() {
        let mut kinds: std::collections::BTreeMap<&str, &str> = std::collections::BTreeMap::new();
        for item_type in ITEM_TYPES {
            for field in built_ins(item_type) {
                let was = kinds.insert(field.key, field.kind);
                assert!(
                    was.is_none_or(|kind| kind == field.kind),
                    "`{}` is both {:?} and {}",
                    field.key,
                    was,
                    field.kind
                );
            }
        }
    }

    #[test]
    fn a_card_expiry_keeps_month_precision_without_inventing_a_day() {
        assert_eq!(normalise_date("08/27").as_deref(), Some("2027-08"));
        assert_eq!(normalise_date("8 / 2027").as_deref(), Some("2027-08"));
        assert_eq!(normalise_date("2027-08").as_deref(), Some("2027-08"));
        assert_eq!(normalise_date("2027-08-05").as_deref(), Some("2027-08"));
        assert_eq!(normalise_date("02/28").as_deref(), Some("2028-02"));
        assert_eq!(normalise_date("02/27").as_deref(), Some("2027-02"));
        assert_eq!(normalise_date("02/00").as_deref(), Some("2000-02"));
        assert_eq!(normalise_date("13/27"), None);
        assert_eq!(normalise_date("soon"), None);
        assert_eq!(month_last_day("2028-02"), Some((2028, 2, 29)));
        assert_eq!(month_last_day("2027-02"), Some((2027, 2, 28)));
        assert_eq!(expiry_display("2027-08").as_deref(), Some("08/27"));
    }

    #[test]
    fn the_template_types_seal_only_the_value_that_is_the_credential() {
        assert_eq!(secret_keys_of("passport"), ["passport_number", "notes"]);
        assert_eq!(secret_keys_of("crypto_wallet").len(), 4);
        assert!(secret_keys_of("login").contains(&"otp_seed"));
        assert!(secret_keys_of("login").contains(&"recovery_codes"));
        assert!(secret_keys().contains(&"notes"));
        assert!(secret_keys().contains(&"card_number"));
        // A dated field is plain.
        assert_eq!(
            built_in("passport", "expires").map(|f| f.kind),
            Some("date")
        );
    }
}
