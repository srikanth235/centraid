use std::io::BufReader;

use centraid_vault::commands::locker_portable::{
    ImportFormat, ImportRefusal, ImportedValue, MAX_IMPORT_BYTES, parse_import, parse_import_reader,
};

fn field<'a>(
    item: &'a centraid_vault::commands::locker_portable::ImportedItem,
    key: &str,
) -> &'a centraid_vault::commands::locker_portable::ImportedField {
    item.fields
        .iter()
        .find(|f| f.field_key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing field `{key}` on `{}`", item.title))
}

fn plain_val(f: &centraid_vault::commands::locker_portable::ImportedField) -> &str {
    match &f.value {
        ImportedValue::Plain(v) => v.as_str(),
        ImportedValue::Secret(_) => panic!("expected plain value"),
    }
}

fn secret_val(f: &centraid_vault::commands::locker_portable::ImportedField) -> &str {
    match &f.value {
        ImportedValue::Secret(v) => v.as_str(),
        ImportedValue::Plain(_) => panic!("expected secret value"),
    }
}

#[test]
fn bitwarden_json_parses_all_four_item_types_match_modes_androidapp_reprompt_and_history() {
    let json = r#"{
      "encrypted": false,
      "folders": [{ "id": "f1", "name": "Work" }],
      "items": [
        {
          "type": 1,
          "reprompt": 1,
          "name": "Example Corp",
          "notes": "Login secret memo",
          "favorite": true,
          "fields": [
            { "name": "Tenant", "value": "acme", "type": 0 },
            { "name": "Recovery PIN", "value": "998877", "type": 1 }
          ],
          "login": {
            "uris": [
              { "match": null, "uri": "https://example.com/a" },
              { "match": 0, "uri": "https://example.com/b" },
              { "match": 1, "uri": "https://sub.example.com" },
              { "match": 2, "uri": "https://example.com/app/" },
              { "match": 3, "uri": "https://example.com/login" },
              { "match": 4, "uri": "^https://[a-z]+\\.example\\.org/auth$" },
              { "match": 4, "uri": "[unclosed-regex" },
              { "match": 5, "uri": "https://never.example" },
              { "match": 1, "uri": "androidapp://com.example.corp" }
            ],
            "username": "ada@example.com",
            "password": "current-login-secret-9z",
            "totp": "otpauth://totp/Example:ada?secret=jbsw-y3dp-ehpk-3pxp&issuer=Example"
          },
          "passwordHistory": [
            { "lastUsedDate": "2024-01-15T10:00:00.1234567Z", "password": "hist-secret-1" },
            { "lastUsedDate": "2025-02-20T12:00:00Z", "password": "hist-secret-2" }
          ]
        },
        {
          "type": 2,
          "reprompt": 0,
          "name": "Vault Note",
          "notes": "Private secure note body",
          "favorite": false,
          "secureNote": { "type": 0 }
        },
        {
          "type": 3,
          "name": "Corporate Visa",
          "favorite": false,
          "notes": "Card memo",
          "card": {
            "cardholderName": "Ada Lovelace",
            "brand": "Visa",
            "number": "4111111111111111",
            "expMonth": "8",
            "expYear": "2027",
            "code": "742"
          }
        },
        {
          "type": 4,
          "name": "Passport Identity",
          "identity": {
            "title": "Dr",
            "firstName": "Ada",
            "middleName": "Augusta",
            "lastName": "Lovelace",
            "username": "ada",
            "company": "Analytical Engine",
            "email": "ada@engine.example",
            "phone": "+44 20 7946 0000",
            "address1": "10 Downing St",
            "address2": "Flat 2",
            "city": "London",
            "state": "Greater London",
            "postalCode": "SW1A 2AA",
            "country": "UK",
            "ssn": "123-45-6789",
            "passportNumber": "P987654",
            "licenseNumber": "DL554433"
          }
        }
      ]
    }"#;

    let parsed = parse_import(json.as_bytes(), Some("/tmp/exports/bitwarden_export.json"))
        .expect("parses Bitwarden JSON");
    assert_eq!(parsed.format, ImportFormat::BitwardenJson);
    assert_eq!(parsed.arrived_label, "bitwarden_export.json");
    assert_eq!(parsed.items.len(), 4);

    let debug_dump = format!("{parsed:?}");
    for secret in [
        "current-login-secret-9z",
        "hist-secret-1",
        "hist-secret-2",
        "998877",
        "JBSWY3DPEHPK3PXP",
        "Private secure note body",
        "4111111111111111",
        "742",
        "123-45-6789",
        "P987654",
        "DL554433",
    ] {
        assert!(!debug_dump.contains(secret), "Debug output leaked {secret}");
    }

    let login = &parsed.items[0];
    assert_eq!(login.item_type, "login");
    assert!(login.favorite);
    assert!(login.reprompt);
    assert_eq!(plain_val(field(login, "username")), "ada@example.com");
    assert_eq!(
        secret_val(field(login, "password")),
        "current-login-secret-9z"
    );
    assert_eq!(secret_val(field(login, "otp_seed")), "JBSWY3DPEHPK3PXP");
    assert_eq!(secret_val(field(login, "notes")), "Login secret memo");

    let urls: Vec<(&str, Option<&str>)> = login
        .fields
        .iter()
        .filter(|f| f.field_key.as_deref() == Some("url"))
        .map(|f| (plain_val(f), f.match_mode.as_deref()))
        .collect();
    assert_eq!(
        urls,
        vec![
            ("https://example.com/a", None),
            ("https://example.com/b", Some("domain")),
            ("https://sub.example.com", Some("host")),
            ("https://example.com/app/", Some("starts_with")),
            ("https://example.com/login", Some("exact")),
            (r"^https://[a-z]+\.example\.org/auth$", Some("regex")),
            ("[unclosed-regex", Some("never")),
            ("https://never.example", Some("never")),
            ("androidapp://com.example.corp", Some("host")),
        ]
    );
    assert!(
        parsed
            .warnings
            .iter()
            .any(|w| w.reason.contains("regular expression"))
    );

    let tenant = login
        .fields
        .iter()
        .find(|f| f.label.as_deref() == Some("Tenant"))
        .unwrap();
    assert_eq!(tenant.kind, "text");
    assert_eq!(plain_val(tenant), "acme");

    let recovery_pin = login
        .fields
        .iter()
        .find(|f| f.label.as_deref() == Some("Recovery PIN"))
        .unwrap();
    assert_eq!(recovery_pin.kind, "sealed");
    assert_eq!(secret_val(recovery_pin), "998877");

    assert_eq!(login.password_history.len(), 2);
    assert_eq!(login.password_history[0].value.as_str(), "hist-secret-1");
    assert_eq!(
        login.password_history[0].last_used_at.as_deref(),
        Some("2024-01-15T10:00:00.123Z")
    );
    assert_eq!(login.password_history[1].value.as_str(), "hist-secret-2");
    assert_eq!(
        login.password_history[1].last_used_at.as_deref(),
        Some("2025-02-20T12:00:00.000Z")
    );

    let note = &parsed.items[1];
    assert_eq!(note.item_type, "note");
    assert!(!note.favorite);
    assert!(!note.reprompt);
    assert_eq!(
        secret_val(field(note, "content")),
        "Private secure note body"
    );

    let card = &parsed.items[2];
    assert_eq!(card.item_type, "card");
    assert_eq!(plain_val(field(card, "cardholder")), "Ada Lovelace");
    assert_eq!(secret_val(field(card, "card_number")), "4111111111111111");
    assert_eq!(plain_val(field(card, "expiry")), "2027-08");
    assert_eq!(secret_val(field(card, "cvv")), "742");
    assert_eq!(plain_val(field(card, "brand")), "Visa");

    let ident = &parsed.items[3];
    assert_eq!(ident.item_type, "identity");
    assert_eq!(plain_val(field(ident, "honorific")), "Dr");
    assert_eq!(plain_val(field(ident, "first_name")), "Ada");
    assert_eq!(plain_val(field(ident, "middle_name")), "Augusta");
    assert_eq!(plain_val(field(ident, "last_name")), "Lovelace");
    assert_eq!(plain_val(field(ident, "username")), "ada");
    assert_eq!(plain_val(field(ident, "company")), "Analytical Engine");
    assert_eq!(plain_val(field(ident, "email")), "ada@engine.example");
    assert_eq!(plain_val(field(ident, "phone")), "+44 20 7946 0000");
    assert_eq!(plain_val(field(ident, "address")), "10 Downing St");
    assert_eq!(plain_val(field(ident, "address_line_two")), "Flat 2");
    assert_eq!(plain_val(field(ident, "city")), "London");
    assert_eq!(plain_val(field(ident, "state")), "Greater London");
    assert_eq!(plain_val(field(ident, "postal_code")), "SW1A 2AA");
    assert_eq!(plain_val(field(ident, "country")), "UK");
    assert_eq!(secret_val(field(ident, "national_id")), "123-45-6789");
    assert_eq!(secret_val(field(ident, "passport_number")), "P987654");
    assert_eq!(secret_val(field(ident, "licence_number")), "DL554433");
}

#[test]
fn bitwarden_json_refuses_encrypted_exports() {
    for text in ["__CENTRAID_BW_ENCRYPTED__", "__CENTRAID_TOO_MANY_ITEMS__"] {
        let invalid = format!(r#"{{"encrypted":"{text}","items":[]}}"#);
        assert!(matches!(
            parse_import(invalid.as_bytes(), None),
            Err(ImportRefusal::MalformedJson(_))
        ));
    }

    let password_protected = r#"{
      "encrypted": true,
      "passwordProtected": true,
      "encKeyValidation_DO_NOT_VERIFY": "2.abc|def|ghi",
      "data": "2.encrypted-payload"
    }"#;
    assert_eq!(
        parse_import(password_protected.as_bytes(), None).unwrap_err(),
        ImportRefusal::EncryptedBitwardenJson
    );

    let trailing_encrypted_flag = r#"{
      "items": [{ "type": 1, "name": "Test" }],
      "encrypted": true
    }"#;
    assert_eq!(
        parse_import(trailing_encrypted_flag.as_bytes(), None).unwrap_err(),
        ImportRefusal::EncryptedBitwardenJson
    );
}

#[test]
fn bitwarden_csv_parses_logins_notes_multiline_quoted_cells_and_custom_fields() {
    let csv = concat!(
        "folder,favorite,type,name,notes,fields,reprompt,login_uri,login_username,login_password,login_totp\r\n",
        "Personal,1,login,\"Bank, \"\"Main\"\"\",\"Line 1\nLine 2\",\"PIN: 4321\nHint: Street\",1,\"https://bank.example\nandroidapp://com.bank.app\",ada,bw-csv-pass,JBSWY3DPEHPK3PXP\r\n",
        ",0,note,WiFi Backup,\"Secret wifi note\",,0,,,,\r\n",
    );

    let reader = BufReader::with_capacity(32, csv.as_bytes());
    let parsed = parse_import_reader(reader, Some("bw.csv")).expect("parses Bitwarden CSV");
    assert_eq!(parsed.format, ImportFormat::BitwardenCsv);
    assert_eq!(parsed.arrived_label, "bw.csv");
    assert_eq!(parsed.items.len(), 2);

    let bank = &parsed.items[0];
    assert_eq!(bank.title, "Bank, \"Main\"");
    assert!(bank.favorite);
    assert!(bank.reprompt);
    assert_eq!(plain_val(field(bank, "username")), "ada");
    assert_eq!(secret_val(field(bank, "password")), "bw-csv-pass");
    assert_eq!(secret_val(field(bank, "notes")), "Line 1\nLine 2");
    assert_eq!(secret_val(field(bank, "otp_seed")), "JBSWY3DPEHPK3PXP");

    let uris: Vec<&str> = bank
        .fields
        .iter()
        .filter(|f| f.field_key.as_deref() == Some("url"))
        .map(plain_val)
        .collect();
    assert_eq!(
        uris,
        vec!["https://bank.example", "androidapp://com.bank.app"]
    );

    let pin = bank
        .fields
        .iter()
        .find(|f| f.label.as_deref() == Some("PIN"))
        .unwrap();
    assert_eq!(pin.kind, "sealed");
    assert_eq!(secret_val(pin), "4321");

    let note = &parsed.items[1];
    assert_eq!(note.item_type, "note");
    assert!(!note.favorite);
    assert!(!note.reprompt);
    assert_eq!(secret_val(field(note, "content")), "Secret wifi note");
}

#[test]
fn browser_csv_auto_detects_chrome_firefox_and_safari() {
    let chrome = "\u{FEFF}name,url,username,password,note\nGitHub,https://github.com/login,octo,gh-secret,work acct\n";
    let parsed_chrome = parse_import(chrome.as_bytes(), Some("Chrome Passwords.csv")).unwrap();
    assert_eq!(parsed_chrome.format, ImportFormat::ChromeCsv);
    assert_eq!(parsed_chrome.items.len(), 1);
    assert_eq!(parsed_chrome.items[0].title, "GitHub");
    assert_eq!(
        plain_val(field(&parsed_chrome.items[0], "username")),
        "octo"
    );
    assert_eq!(
        secret_val(field(&parsed_chrome.items[0], "password")),
        "gh-secret"
    );
    assert_eq!(
        secret_val(field(&parsed_chrome.items[0], "notes")),
        "work acct"
    );

    let firefox = "url,username,password,httpRealm,formActionOrigin,guid,timeCreated,timeLastUsed,timePasswordChanged\nhttps://sub.mozilla.org:8443/signin,fox,ff-secret,,https://sub.mozilla.org:8443,{123},1,2,3\n";
    let parsed_firefox = parse_import(firefox.as_bytes(), None).unwrap();
    assert_eq!(parsed_firefox.format, ImportFormat::FirefoxCsv);
    assert_eq!(parsed_firefox.arrived_label, "logins.csv");
    assert_eq!(parsed_firefox.items.len(), 1);
    assert_eq!(parsed_firefox.items[0].title, "sub.mozilla.org");
    assert_eq!(
        plain_val(field(&parsed_firefox.items[0], "url")),
        "https://sub.mozilla.org:8443/signin"
    );
    assert_eq!(
        secret_val(field(&parsed_firefox.items[0], "password")),
        "ff-secret"
    );

    let safari = "Title,URL,Username,Password,Notes,OTPAuth\nApple,https://appleid.apple.com,ada,safari-pass,personal,otpauth://totp/Apple:ada?secret=GEZDGNBVGY3TQOJQ\n";
    let parsed_safari = parse_import(safari.as_bytes(), Some("Passwords.csv")).unwrap();
    assert_eq!(parsed_safari.format, ImportFormat::SafariCsv);
    assert_eq!(parsed_safari.items.len(), 1);
    assert_eq!(parsed_safari.items[0].title, "Apple");
    assert_eq!(
        secret_val(field(&parsed_safari.items[0], "password")),
        "safari-pass"
    );
    assert_eq!(
        secret_val(field(&parsed_safari.items[0], "otp_seed")),
        "GEZDGNBVGY3TQOJQ"
    );
}

#[test]
fn import_budget_refuses_streams_over_16_mib_and_handles_chunked_json() {
    let mut oversized = vec![b' '; MAX_IMPORT_BYTES + 1];
    oversized[0] = b'{';
    oversized[MAX_IMPORT_BYTES] = b'}';
    assert_eq!(
        parse_import(&oversized, None).unwrap_err(),
        ImportRefusal::TooLarge
    );

    let json =
        br#"{"encrypted":false,"items":[{"type":2,"name":"Chunked","notes":"chunk-secret"}]}"#;
    let reader = BufReader::with_capacity(13, &json[..]);
    let parsed = parse_import_reader(reader, None).expect("parses across small chunks");
    assert_eq!(parsed.items.len(), 1);
    assert_eq!(
        secret_val(field(&parsed.items[0], "content")),
        "chunk-secret"
    );
}
