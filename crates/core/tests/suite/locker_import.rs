use crate::common;

use centraid_core::locker_import::import_bytes;
use centraid_core::rooms::RoomCtx;
use centraid_domain::apps::entity::EARLIER_VERSIONS;
use centraid_domain::apps::locker::{FIELDS_OF_ITEM, ITEM_BY_ID};
use centraid_domain::read::{Args, Reader};
use centraid_vault::commands::locker_portable::ImportFormat;

#[test]
fn refuses_import_when_locker_is_locked_and_writes_nothing() {
    let sample = common::chat::sample_with_seed(common::seed());
    let payload = br#"{
      "encrypted": false,
      "items": [
        {
          "type": 1,
          "name": "Locked Test",
          "login": {
            "username": "ada",
            "password": "MUST-NOT-LAND-WHEN-LOCKED"
          }
        }
      ]
    }"#;

    let err = import_bytes(&sample.handle, payload, Some("bw.json"))
        .expect_err("locked Locker must refuse import");
    assert!(err.to_string().contains("locked"), "{err}");

    let db_bytes = std::fs::read(sample.vault_path()).expect("reads vault file");
    assert!(
        !common::contains(&db_bytes, b"MUST-NOT-LAND-WHEN-LOCKED"),
        "secret leaked into vault bytes"
    );
    assert!(!common::contains(&db_bytes, b"Locked Test"));
}

#[test]
fn bitwarden_json_import_seals_all_types_stars_reprompts_and_reveals_password_and_history() {
    let sample = common::chat::sample_with_seed(common::seed());
    sample
        .handle
        .locker_unlock()
        .expect("Locker unlocks with vault seed");

    let payload = br#"{
      "encrypted": false,
      "items": [
        {
          "type": 1,
          "reprompt": 1,
          "name": "Bank Login",
          "notes": "SECRET-BANK-MEMO-1a2b",
          "favorite": true,
          "fields": [
            { "name": "Customer ID", "value": "C-88412", "type": 0 },
            { "name": "Support PIN", "value": "SECRET-SUPPORT-PIN-3c4d", "type": 1 }
          ],
          "login": {
            "uris": [
              { "match": 1, "uri": "https://bank.example/login" },
              { "match": 3, "uri": "androidapp://com.bank.mobile" }
            ],
            "username": "ada@bank.example",
            "password": "SECRET-CURRENT-PW-5e6f",
            "totp": "otpauth://totp/Bank:ada?secret=JBSWY3DPEHPK3PXP&issuer=Bank"
          },
          "passwordHistory": [
            { "lastUsedDate": "2024-01-15T10:00:00.1234567Z", "password": "SECRET-OLD-PW-1-7g8h" },
            { "lastUsedDate": "2025-02-20T12:00:00Z", "password": "SECRET-OLD-PW-2-9i0j" }
          ]
        },
        {
          "type": 2,
          "name": "Recovery Note",
          "notes": "SECRET-NOTE-CONTENT-k1l2"
        },
        {
          "type": 3,
          "name": "Travel Card",
          "card": {
            "cardholderName": "Ada Lovelace",
            "brand": "Mastercard",
            "number": "SECRET-CARD-NUM-550011223344",
            "expMonth": "08",
            "expYear": "2027",
            "code": "SECRET-CVV-991"
          }
        },
        {
          "type": 4,
          "name": "UK Identity",
          "identity": {
            "firstName": "Ada",
            "lastName": "Lovelace",
            "ssn": "SECRET-NATIONAL-ID-m3n4",
            "passportNumber": "SECRET-PASSPORT-o5p6",
            "licenseNumber": "SECRET-LICENCE-q7r8"
          }
        }
      ]
    }"#;

    let summary = import_bytes(&sample.handle, payload, Some("export.json"))
        .expect("unlocked Locker imports Bitwarden JSON");
    assert_eq!(summary.format, ImportFormat::BitwardenJson);
    assert_eq!(summary.imported, 4);
    assert!(
        summary.failed_items.is_empty(),
        "{:?}",
        summary.failed_items
    );
    assert_eq!(summary.imported_item_ids.len(), 4);

    let reader = Reader::open(sample.vault_path()).expect("reader opens");
    let login_id = &summary.imported_item_ids[0];
    let note_id = &summary.imported_item_ids[1];
    let card_id = &summary.imported_item_ids[2];
    let ident_id = &summary.imported_item_ids[3];

    let login_detail = reader
        .run(&ITEM_BY_ID, &Args::new().text("id", login_id))
        .expect("reads login detail")
        .rows
        .remove(0);
    assert_eq!(login_detail.title, "Bank Login");
    assert!(login_detail.reprompt);
    assert!(login_detail.starred_at.is_some());
    assert_eq!(login_detail.arrived_via, None);

    let login_fields = reader
        .run(&FIELDS_OF_ITEM, &Args::new().text("item_id", login_id))
        .expect("reads login fields")
        .rows;

    let pwd_meta = login_fields
        .iter()
        .find(|f| f.field_key.as_deref() == Some("password"))
        .unwrap();
    assert_eq!(pwd_meta.value_text, None);
    let revealed_pwd = sample
        .handle
        .locker_reveal_field(login_id, &pwd_meta.id)
        .expect("reveals current password");
    assert_eq!(revealed_pwd.as_str(), "SECRET-CURRENT-PW-5e6f");

    let custom_pin_meta = login_fields
        .iter()
        .find(|f| f.label == "Support PIN")
        .unwrap();
    assert_eq!(custom_pin_meta.value_text, None);
    assert_eq!(
        sample
            .handle
            .locker_reveal_field(login_id, &custom_pin_meta.id)
            .unwrap()
            .as_str(),
        "SECRET-SUPPORT-PIN-3c4d"
    );

    let otp_meta = login_fields
        .iter()
        .find(|f| f.field_key.as_deref() == Some("otp_seed"))
        .unwrap();
    let expected_code =
        centraid_core::locker_totp::code_at("JBSWY3DPEHPK3PXP", sample.handle.now_ms())
            .expect("computes expected code");
    let got_code = sample
        .handle
        .locker_otp_code(login_id, &otp_meta.id)
        .expect("computes live TOTP code");
    assert_eq!(got_code.code, expected_code.code);

    assert!(login_fields.iter().any(|f| {
        f.field_key.as_deref() == Some("url")
            && f.value_text.as_deref() == Some("androidapp://com.bank.mobile")
            && f.match_mode.as_deref() == Some("exact")
    }));

    let revisions = reader
        .run(&EARLIER_VERSIONS, &Args::new().text("id", login_id))
        .expect("reads password history revisions")
        .rows;
    assert_eq!(revisions.len(), 2);
    let mut revealed_history = Vec::new();
    for rev in &revisions {
        let val = sample
            .handle
            .locker_reveal_earlier_field(login_id, rev.seq, &pwd_meta.id)
            .expect("reveals historical password");
        revealed_history.push(val.to_string());
    }
    assert!(revealed_history.contains(&"SECRET-OLD-PW-1-7g8h".to_owned()));
    assert!(revealed_history.contains(&"SECRET-OLD-PW-2-9i0j".to_owned()));

    let note_fields = reader
        .run(&FIELDS_OF_ITEM, &Args::new().text("item_id", note_id))
        .unwrap()
        .rows;
    let content_meta = note_fields
        .iter()
        .find(|f| f.field_key.as_deref() == Some("content"))
        .unwrap();
    assert_eq!(
        sample
            .handle
            .locker_reveal_field(note_id, &content_meta.id)
            .unwrap()
            .as_str(),
        "SECRET-NOTE-CONTENT-k1l2"
    );

    let card_fields = reader
        .run(&FIELDS_OF_ITEM, &Args::new().text("item_id", card_id))
        .unwrap()
        .rows;
    assert_eq!(
        card_fields
            .iter()
            .find(|f| f.field_key.as_deref() == Some("expiry"))
            .and_then(|f| f.value_text.as_deref()),
        Some("2027-08")
    );
    let cvv_meta = card_fields
        .iter()
        .find(|f| f.field_key.as_deref() == Some("cvv"))
        .unwrap();
    assert_eq!(
        sample
            .handle
            .locker_reveal_field(card_id, &cvv_meta.id)
            .unwrap()
            .as_str(),
        "SECRET-CVV-991"
    );

    let ident_fields = reader
        .run(&FIELDS_OF_ITEM, &Args::new().text("item_id", ident_id))
        .unwrap()
        .rows;
    let ssn_meta = ident_fields
        .iter()
        .find(|f| f.field_key.as_deref() == Some("national_id"))
        .unwrap();
    assert_eq!(
        sample
            .handle
            .locker_reveal_field(ident_id, &ssn_meta.id)
            .unwrap()
            .as_str(),
        "SECRET-NATIONAL-ID-m3n4"
    );

    // Locking invalidates reveals and imports.
    sample.handle.locker_lock().expect("locks Locker");
    assert!(
        sample
            .handle
            .locker_reveal_field(login_id, &pwd_meta.id)
            .is_err()
    );
    assert!(
        sample
            .handle
            .locker_reveal_earlier_field(login_id, revisions[0].seq, &pwd_meta.id)
            .is_err()
    );
    assert!(import_bytes(&sample.handle, payload, Some("export.json")).is_err());

    let db_bytes = std::fs::read(sample.vault_path()).expect("reads vault file");
    for secret in [
        b"SECRET-BANK-MEMO-1a2b".as_slice(),
        b"SECRET-SUPPORT-PIN-3c4d".as_slice(),
        b"SECRET-CURRENT-PW-5e6f".as_slice(),
        b"SECRET-OLD-PW-1-7g8h".as_slice(),
        b"SECRET-OLD-PW-2-9i0j".as_slice(),
        b"JBSWY3DPEHPK3PXP".as_slice(),
        b"SECRET-NOTE-CONTENT-k1l2".as_slice(),
        b"SECRET-CARD-NUM-550011223344".as_slice(),
        b"SECRET-CVV-991".as_slice(),
        b"SECRET-NATIONAL-ID-m3n4".as_slice(),
        b"SECRET-PASSPORT-o5p6".as_slice(),
        b"SECRET-LICENCE-q7r8".as_slice(),
    ] {
        assert!(
            !common::contains(&db_bytes, secret),
            "plaintext secret leaked into SQLite database"
        );
    }
}

#[test]
fn csv_imports_stamp_arrived_via_csv_and_seal_browser_secrets() {
    let sample = common::chat::sample_with_seed(common::seed());
    sample.handle.locker_unlock().expect("Locker unlocks");

    let chrome_csv = b"name,url,username,password,note\nGitLab,https://gitlab.com,ada,SECRET-CHROME-PW-x1y2,SECRET-CHROME-NOTE-z3w4\n";
    let chrome_summary = import_bytes(&sample.handle, chrome_csv, Some("/Downloads/chrome.csv"))
        .expect("imports Chrome CSV");
    assert_eq!(chrome_summary.format, ImportFormat::ChromeCsv);
    assert_eq!(chrome_summary.imported, 1);

    let reader = Reader::open(sample.vault_path()).expect("reader opens");
    let item_id = &chrome_summary.imported_item_ids[0];
    let detail = reader
        .run(&ITEM_BY_ID, &Args::new().text("id", item_id))
        .unwrap()
        .rows
        .remove(0);
    assert_eq!(detail.arrived_via.as_deref(), Some("csv"));
    assert_eq!(detail.arrived_label.as_deref(), Some("chrome.csv"));

    let fields = reader
        .run(&FIELDS_OF_ITEM, &Args::new().text("item_id", item_id))
        .unwrap()
        .rows;
    let pwd_meta = fields
        .iter()
        .find(|f| f.field_key.as_deref() == Some("password"))
        .unwrap();
    assert_eq!(
        sample
            .handle
            .locker_reveal_field(item_id, &pwd_meta.id)
            .unwrap()
            .as_str(),
        "SECRET-CHROME-PW-x1y2"
    );

    let safari_csv = b"Title,URL,Username,Password,Notes,OTPAuth\nCloud,https://cloud.example,ada,SECRET-SAFARI-PW-a9b8,,otpauth://totp/Cloud:ada?secret=GEZDGNBVGY3TQOJQ\n";
    let safari_summary =
        import_bytes(&sample.handle, safari_csv, Some("Safari.csv")).expect("imports Safari CSV");
    assert_eq!(safari_summary.format, ImportFormat::SafariCsv);
    assert_eq!(safari_summary.imported, 1);

    let db_bytes = std::fs::read(sample.vault_path()).expect("reads vault file");
    for secret in [
        b"SECRET-CHROME-PW-x1y2".as_slice(),
        b"SECRET-CHROME-NOTE-z3w4".as_slice(),
        b"SECRET-SAFARI-PW-a9b8".as_slice(),
        b"GEZDGNBVGY3TQOJQ".as_slice(),
    ] {
        assert!(!common::contains(&db_bytes, secret));
    }
}
