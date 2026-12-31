//! Statement readers are the same pure parsers the preview and the one-write
//! importer use; the command preserves source identity and offers one Undo.

use crate::common;

use common::world::World;
use serde_json::{Value, json};

fn account(w: &World) -> String {
    w.ok(
        "account.add",
        json!({ "title": "Everyday", "type": "checking", "currency": "USD" }),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn row(external_id: &str, description: &str, amount_minor: i64) -> Value {
    json!({
        "external_id": external_id,
        "posted_on": "2026-03-02",
        "amount": centraid_vault::commands::money::magnitude(amount_minor, "USD"), "flow": centraid_vault::commands::money::flow(amount_minor),
        "description": description,
        "source": "csv"
    })
}

fn row_status(external_id: &str, description: &str, amount_minor: i64, status: &str) -> Value {
    let mut row = row(external_id, description, amount_minor);
    row["status"] = json!(status);
    row
}

#[test]
fn shared_csv_reader_and_atomic_import_keep_identity_and_one_undo() {
    use centraid_vault::commands::txn_import::{CsvOptions, read_csv};

    let parsed = read_csv(
        b"Date,Description,Amount\n2026-03-02,Cafe,-4.20\n",
        &CsvOptions::new("USD"),
    )
    .unwrap();
    assert_eq!(parsed.readable().count(), 1);
    let w = World::new("statement-import");
    let account = account(&w);
    let key = "csv:stable-row-1";
    let first = w.ok(
        "transaction.import",
        json!({"account_id": account, "rows": [row_status(key, "Cafe", -420, "pending")]}),
    );
    assert_eq!(first["added"], 1);
    assert_eq!(first["created_ids"].as_array().unwrap().len(), 1);
    assert_eq!(first["created_items"][0]["expected_rev"], 0);
    let id = first["created_ids"][0].as_str().unwrap().to_owned();
    w.ok("entity.retitle", json!({ "id": id, "title": "My Cafe" }));

    let changed = w.ok(
        "transaction.import",
        json!({
            "account_id": account,
            "rows": [row_status(key, "Cafe revised", -420, "posted"), row("csv:stable-row-2", "Tea", -180)]
        }),
    );
    assert_eq!(
        changed["updated_items"].as_array().unwrap().len(),
        1,
        "{changed}"
    );
    assert_eq!(changed["updated_items"][0]["id"], id);
    assert_eq!(changed["updated_items"][0]["seq"], 2);
    assert_eq!(changed["updated_items"][0]["expected_rev"], 2);
    assert_eq!(changed["created_items"].as_array().unwrap().len(), 1);
    let undone = w.ok(
        "history.restore_many",
        json!({
            "items": changed["updated_items"].clone(),
            "trash_items": changed["created_items"].clone()
        }),
    );
    assert_eq!(undone["items"][0]["restored"], true);

    // An unchanged re-import has no inverse targets and creates no duplicate.
    let again = w.ok(
        "transaction.import",
        json!({"account_id": account, "rows": [row(key, "Cafe", -420)]}),
    );
    assert!(again["created_items"].as_array().unwrap().is_empty());
    assert!(again["updated_items"].as_array().unwrap().is_empty());
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM txn t JOIN entity e ON e.id=t.id WHERE e.deleted_at IS NULL",
            &[]
        ),
        1
    );
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&id]),
        "My Cafe",
        "the member's title remains their edit"
    );

    let before = w.one::<i64>("SELECT writes FROM vault", &[]);
    let refused = w.refused(
        "transaction.import",
        json!({
            "account_id": account,
            "rows": [row("csv:valid", "Good", -50), {
                "external_id": "csv:bad", "posted_on": "2026-02-31", "amount": "0.40", "flow": "out",
                "description": "Bad", "source": "csv"
            }]
        }),
    );
    assert!(refused.contains("Couldn’t read the date in row 2."));
    assert_eq!(w.one::<i64>("SELECT writes FROM vault", &[]), before);
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM txn t JOIN entity e ON e.id=t.id WHERE e.deleted_at IS NULL",
            &[]
        ),
        1
    );
}

#[test]
fn import_undo_restores_csv_profile_and_ofx_checkpoint_with_rows() {
    let w = World::new("statement-import-metadata-undo");
    let csv_account = account(&w);
    let layout = json!({
        "header_fingerprint": "0123456789abcdef0123456789abcdef",
        "delimiter": ",",
        "skip_lines": 1,
        "date_order": "ymd",
        "sign_mode": "signed",
        "date_col": 0,
        "amount_col": 2,
        "debit_col": null,
        "credit_col": null,
        "desc_col": 1,
        "memo_col": null,
        "indicator_col": null,
        "indicator_out_value": null
    });
    let csv = w.ok(
        "transaction.import",
        json!({
            "account_id": csv_account,
            "rows": [row("csv:metadata", "CSV import", -250)],
            "layout": layout
        }),
    );
    assert_eq!(csv["statement_layouts"][0]["expected_layout"], layout);
    assert_eq!(csv["statement_layouts"][0]["restore_layout"], Value::Null);
    assert_eq!(csv["checkpoints"], json!([]));
    assert_eq!(
        w.one::<String>(
            "SELECT json_extract(config, '$.header_fingerprint') FROM origin WHERE fills = ?1",
            &[csv_account.as_str()]
        ),
        "0123456789abcdef0123456789abcdef"
    );
    w.ok(
        "history.restore_many",
        json!({
            "trash_items": csv["created_items"],
            "statement_layouts": csv["statement_layouts"]
        }),
    );
    assert_eq!(
        w.one::<Option<String>>(
            "SELECT config FROM origin WHERE fills = ?1",
            &[csv_account.as_str()]
        ),
        None
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM entity e JOIN source s ON s.entity_id = e.id
             WHERE s.external_id = 'csv:metadata' AND e.deleted_at IS NOT NULL",
            &[]
        ),
        1,
        "Undo trashes only the newly imported line and keeps its source tombstone"
    );

    let ofx_account = w.ok(
        "account.add",
        json!({ "title": "OFX account", "type": "checking", "currency": "USD" }),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut ofx_row = row("ofx:metadata", "OFX import", -400);
    ofx_row["source"] = json!("ofx");
    let ofx = w.ok(
        "transaction.import",
        json!({
            "account_id": ofx_account,
            "rows": [ofx_row],
            "checkpoint": { "as_of": "2026-03-02", "balance": "96.00"}
        }),
    );
    assert_eq!(ofx["statement_layouts"], json!([]));
    assert_eq!(ofx["checkpoints"][0]["expected_balance"], "96.00");
    assert_eq!(ofx["checkpoints"][0]["restore_balance"], Value::Null);
    assert_eq!(
        w.one::<i64>(
            "SELECT balance_minor FROM checkpoint WHERE account_id = ?1 AND day = '2026-03-02'",
            &[ofx_account.as_str()]
        ),
        9600
    );
    w.ok(
        "history.restore_many",
        json!({
            "trash_items": ofx["created_items"],
            "checkpoints": ofx["checkpoints"]
        }),
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM checkpoint WHERE account_id = ?1 AND day = '2026-03-02'",
            &[ofx_account.as_str()]
        ),
        0
    );
}

#[test]
fn import_metadata_undo_refuses_stale_layout_or_checkpoint_without_trashing_rows() {
    let w = World::new("statement-import-metadata-stale-undo");
    let csv_account = account(&w);
    let layout = json!({
        "header_fingerprint": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "delimiter": ",",
        "skip_lines": 1,
        "date_order": "ymd",
        "sign_mode": "signed",
        "date_col": 0,
        "amount_col": 2,
        "debit_col": null,
        "credit_col": null,
        "desc_col": 1,
        "memo_col": null,
        "indicator_col": null,
        "indicator_out_value": null
    });
    let csv = w.ok(
        "transaction.import",
        json!({
            "account_id": csv_account,
            "rows": [row("csv:stale-layout", "CSV import", -250)],
            "layout": layout
        }),
    );
    let replacement = json!({
        "header_fingerprint": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        "delimiter": ";",
        "skip_lines": 2,
        "date_order": "dmy",
        "sign_mode": "signed",
        "date_col": 0,
        "amount_col": 1,
        "debit_col": null,
        "credit_col": null,
        "desc_col": 2,
        "memo_col": null,
        "indicator_col": null,
        "indicator_out_value": null
    });
    w.ok(
        "account.remember_layout",
        json!({ "id": csv_account, "layout": replacement }),
    );
    assert!(
        w.refused(
            "history.restore_many",
            json!({
                "trash_items": csv["created_items"],
                "statement_layouts": csv["statement_layouts"]
            })
        )
        .contains("changed")
    );
    let csv_id = csv["created_ids"][0].as_str().unwrap();
    assert_eq!(
        w.one::<Option<String>>("SELECT deleted_at FROM entity WHERE id = ?1", &[csv_id]),
        None
    );
    assert_eq!(
        w.one::<String>(
            "SELECT json_extract(config, '$.header_fingerprint') FROM origin WHERE fills = ?1",
            &[csv_account.as_str()]
        ),
        "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
    );

    let ofx_account = w.ok(
        "account.add",
        json!({ "title": "Second account", "type": "checking", "currency": "USD" }),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut ofx_row = row("ofx:stale-checkpoint", "OFX import", -400);
    ofx_row["source"] = json!("ofx");
    let ofx = w.ok(
        "transaction.import",
        json!({
            "account_id": ofx_account,
            "rows": [ofx_row],
            "checkpoint": { "as_of": "2026-03-02", "balance": "96.00"}
        }),
    );
    w.ok(
        "checkpoint.add",
        json!({ "account_id": ofx_account, "day": "2026-03-02", "balance": "97.00"}),
    );
    assert!(
        w.refused(
            "history.restore_many",
            json!({
                "trash_items": ofx["created_items"],
                "checkpoints": ofx["checkpoints"]
            })
        )
        .contains("changed")
    );
    let ofx_id = ofx["created_ids"][0].as_str().unwrap();
    assert_eq!(
        w.one::<Option<String>>("SELECT deleted_at FROM entity WHERE id = ?1", &[ofx_id]),
        None
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT balance_minor FROM checkpoint WHERE account_id = ?1 AND day = '2026-03-02'",
            &[ofx_account.as_str()]
        ),
        9700
    );
}

#[test]
fn malformed_layout_restore_refuses_before_trashing_imported_rows() {
    let w = World::new("statement-import-malformed-layout-undo");
    let account_id = account(&w);
    let layout = json!({
        "header_fingerprint": "0123456789abcdef0123456789abcdef",
        "delimiter": ",",
        "skip_lines": 1,
        "date_order": "ymd",
        "sign_mode": "signed",
        "date_col": 0,
        "amount_col": 2,
        "debit_col": null,
        "credit_col": null,
        "desc_col": 1,
        "memo_col": null,
        "indicator_col": null,
        "indicator_out_value": null
    });
    let imported = w.ok(
        "transaction.import",
        json!({
            "account_id": account_id,
            "rows": [row("csv:malformed-profile", "Imported", -250)],
            "layout": layout
        }),
    );
    let mut metadata = imported["statement_layouts"].clone();
    metadata[0]["restore_layout"]["delimiter"] = json!("=");
    let refused = w.refused(
        "history.restore_many",
        json!({
            "trash_items": imported["created_items"],
            "statement_layouts": metadata
        }),
    );
    assert!(refused.contains("layout"));
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM entity e JOIN source s ON s.entity_id = e.id
             WHERE s.external_id = 'csv:malformed-profile' AND e.deleted_at IS NULL",
            &[]
        ),
        1,
        "profile validation happens before the imported row is trashed"
    );
    assert_eq!(
        w.one::<String>(
            "SELECT json_extract(config, '$.delimiter') FROM origin WHERE fills = ?1",
            &[account_id.as_str()]
        ),
        ","
    );
}

#[test]
fn csv_detects_value_date_column_only_when_distinct_from_primary_date() {
    use centraid_vault::commands::txn_import::{CsvOptions, read_csv};

    let with_value = read_csv(
        b"Date,Value date,Description,Amount\n2026-03-02,2026-03-01,Cafe,-4.20\n",
        &CsvOptions::new("USD"),
    )
    .unwrap();
    let profile = with_value.profile.as_ref().unwrap();
    assert_eq!(profile.date, 0);
    assert_eq!(profile.value_date, Some(1));
    let (_, row) = with_value.readable().next().unwrap();
    assert_eq!(row.posted_on, "2026-03-02");
    assert_eq!(row.value_date.as_deref(), Some("2026-03-01"));

    let effective_before_posted = read_csv(
        b"Effective date,Posted date,Description,Amount\n2026-03-04,2026-03-05,Bakery,-8.50\n",
        &CsvOptions::new("USD"),
    )
    .unwrap();
    let profile = effective_before_posted.profile.as_ref().unwrap();
    assert_eq!(profile.date, 1);
    assert_eq!(profile.value_date, Some(0));
    let (_, row) = effective_before_posted.readable().next().unwrap();
    assert_eq!(row.posted_on, "2026-03-05");
    assert_eq!(row.value_date.as_deref(), Some("2026-03-04"));

    let only_value = read_csv(
        b"Value date,Description,Amount\n2026-03-01,Cafe,-4.20\n",
        &CsvOptions::new("USD"),
    )
    .unwrap();
    let profile = only_value.profile.as_ref().unwrap();
    assert_eq!(profile.date, 0);
    assert_eq!(profile.value_date, None);
    let (_, row) = only_value.readable().next().unwrap();
    assert_eq!(row.posted_on, "2026-03-01");
    assert_eq!(row.value_date, None);
}

#[test]
fn txn_import_writes_check_number_and_value_date_and_validates_value_date() {
    let w = World::new("statement-import-check-value-date");
    let acc = account(&w);
    let imported = w.ok(
        "transaction.import",
        json!({
            "account_id": acc,
            "rows": [
                {
                    "external_id": "csv:chk-1",
                    "posted_on": "2026-03-05",
                    "value_date": "2026-03-03",
                    "amount": "15.00", "flow": "out",
                    "description": "Rent Check",
                    "check_number": " 1042 ",
                    "source": "csv"
                },
                {
                    "external_id": "csv:chk-blank",
                    "posted_on": "2026-03-06",
                    "value_date": null,
                    "amount": "5.00", "flow": "out",
                    "description": "Coffee",
                    "check_number": "   ",
                    "source": "csv"
                }
            ]
        }),
    );
    let first_id = imported["created_ids"][0].as_str().unwrap();
    let second_id = imported["created_ids"][1].as_str().unwrap();
    assert_eq!(
        w.one::<Option<String>>("SELECT check_number FROM txn WHERE id = ?1", &[first_id]),
        Some("1042".to_owned())
    );
    assert_eq!(
        w.one::<Option<String>>("SELECT value_date FROM txn WHERE id = ?1", &[first_id]),
        Some("2026-03-03".to_owned())
    );
    assert_eq!(
        w.one::<Option<String>>("SELECT check_number FROM txn WHERE id = ?1", &[second_id]),
        None
    );
    assert_eq!(
        w.one::<Option<String>>("SELECT value_date FROM txn WHERE id = ?1", &[second_id]),
        None
    );

    let refused = w.refused(
        "transaction.import",
        json!({
            "account_id": acc,
            "rows": [{
                "external_id": "csv:bad-vd",
                "posted_on": "2026-03-05",
                "value_date": "2026-02-30",
                "amount": "1.00", "flow": "out",
                "description": "Bad",
                "source": "csv"
            }]
        }),
    );
    assert!(refused.contains("value date"));
}
