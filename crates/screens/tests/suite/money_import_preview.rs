//! Repeated statement rows may still update transactions or statement metadata.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::money as money_reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::promise_support::{
    command, last, open, phone, read, rendered, send_all, stage_bytes, tap,
};

fn account(handle: &centraid_core::Handle, external_ref: Option<&str>) -> String {
    let mut input = json!({ "title": "Travel", "type": "checking", "currency": "USD" });
    if let Some(external_ref) = external_ref {
        input["external_ref"] = json!(external_ref);
    }
    command(handle, "account.add", input, "money-import-account")["id"]
        .as_str()
        .expect("account id")
        .to_owned()
}

fn csv_preview(handle: &centraid_core::Handle, bytes: &str) -> wire::RoomShown {
    let start = open(handle, "money/import-csv");
    let asked = send_all(handle, start.instance, tap("csv/pick"));
    let effect = asked
        .effects
        .iter()
        .find_map(|effect| match effect.kind.as_ref() {
            Some(wire::shell_effect::Kind::PickFile(_)) => Some(effect.effect_id),
            _ => None,
        })
        .expect("CSV import asks for a file");
    let picked = send_all(
        handle,
        start.instance,
        wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
            effect_id: effect,
            outcome: Some(wire::shell_effect_result::Outcome::Picked(
                wire::ShellPicked {
                    items: vec![wire::ShellPickedItem {
                        name: "travel.csv".to_owned(),
                        media_type: "text/csv".to_owned(),
                        size: bytes.len() as u64,
                        stage_handle: Some(stage_bytes(handle, "text/csv", bytes.as_bytes())),
                        ..Default::default()
                    }],
                },
            )),
        }),
    );
    last(picked)
}

fn ofx_preview(handle: &centraid_core::Handle, bytes: &str) -> wire::RoomShown {
    let start = open(handle, "money/import-csv");
    let asked = send_all(handle, start.instance, tap("csv/pick"));
    let effect = asked
        .effects
        .iter()
        .find_map(|effect| match effect.kind.as_ref() {
            Some(wire::shell_effect::Kind::PickFile(_)) => Some(effect.effect_id),
            _ => None,
        })
        .expect("OFX import asks for a file");
    let picked = send_all(
        handle,
        start.instance,
        wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
            effect_id: effect,
            outcome: Some(wire::shell_effect_result::Outcome::Picked(
                wire::ShellPicked {
                    items: vec![wire::ShellPickedItem {
                        name: "travel.ofx".to_owned(),
                        media_type: "application/x-ofx".to_owned(),
                        size: bytes.len() as u64,
                        stage_handle: Some(stage_bytes(
                            handle,
                            "application/x-ofx",
                            bytes.as_bytes(),
                        )),
                        ..Default::default()
                    }],
                },
            )),
        }),
    );
    last(picked)
}

fn explicit_save(shown: &wire::RoomShown) -> wire::RoomExplicitSave {
    let room = shown.room.as_ref().expect("import preview");
    let Some(wire::room::State::Ready(ready)) = room.state.as_ref() else {
        panic!("import preview is ready: {}", rendered(shown));
    };
    ready
        .blocks
        .iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Form(form)) => match form.save.as_ref() {
                Some(wire::room_form::Save::Explicit(save)) => Some(save.clone()),
                _ => None,
            },
            _ => None,
        })
        .expect("preview has an explicit action")
}

fn import(handle: &centraid_core::Handle, preview: &wire::RoomShown) -> String {
    let save = explicit_save(preview);
    assert!(save.save_enabled, "{}", rendered(preview));
    let result = send_all(handle, preview.instance, tap(&save.save_selector_id));
    rendered(&last(result))
}

fn set_layout_remembered(
    handle: &centraid_core::Handle,
    preview: &wire::RoomShown,
) -> wire::RoomShown {
    last(send_all(
        handle,
        preview.instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: "field/save-layout".to_owned(),
            seq: 1,
            value: Some(wire::room_change::Value::Flag(true)),
        }),
    ))
}

fn csv(check_number: &str, extra: &str) -> String {
    format!(
        "Date,Description,Amount,Check Number\n2026-10-08,Train fare,-12.34,{check_number}\n{extra}"
    )
}

#[test]
fn known_csv_rows_stay_actionable_update_matches_and_keep_the_saved_layout() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-csv-repeat");
    let account_id = account(&handle, None);

    let first = set_layout_remembered(&handle, &csv_preview(&handle, &csv("004", "")));
    assert!(explicit_save(&first).save_label.contains("1 new row"));
    import(&handle, &first);

    let layout = read(
        &handle,
        &money_reads::ACCOUNT_LAYOUT,
        &Args::new().text("account", &account_id),
    );
    assert!(
        layout
            .first()
            .and_then(|layout| layout.config.as_deref())
            .is_some_and(|config| config.contains("header_fingerprint")),
        "the chosen CSV layout is saved"
    );

    let repeated = csv_preview(&handle, &csv("004", ""));
    let repeated_text = rendered(&repeated);
    let repeated_save = explicit_save(&repeated);
    assert_eq!(repeated_save.save_label, "Check for changes");
    assert!(repeated_save.save_enabled, "{repeated_text}");
    assert!(
        repeated_text.contains("No new rows. Existing matches will be checked for changes."),
        "{repeated_text}"
    );
    assert!(
        repeated_text.contains("Remember this CSV layout"),
        "the layout option stays available on a repeat: {repeated_text}"
    );
    assert!(import(&handle, &repeated).contains("1 unchanged"));

    let changed = csv_preview(&handle, &csv("008", ""));
    let changed_text = rendered(&changed);
    assert_eq!(explicit_save(&changed).save_label, "Check for changes");
    assert!(explicit_save(&changed).save_enabled, "{changed_text}");
    assert!(import(&handle, &changed).contains("1 updated"));

    let transactions = read(
        &handle,
        &money_reads::TXN_BY_ACCOUNT,
        &Args::new().text("account", &account_id),
    );
    assert_eq!(transactions.len(), 1);
    let transaction = read(
        &handle,
        &money_reads::TXN_BY_ID,
        &Args::new().text("id", &transactions[0].id),
    )
    .into_iter()
    .next()
    .expect("the updated transaction");
    assert_eq!(transaction.check_number.as_deref(), Some("008"));
}

#[test]
fn preview_recognizes_matches_in_every_batch_including_the_short_last_one() {
    use std::fmt::Write as _;

    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-csv-batches");
    account(&handle, None);
    let mut file = csv("004", "");
    for i in 0..money_reads::STATEMENT_KNOWN.decl.bound {
        writeln!(file, "2026-10-09,Booking {i},-10.00,005").expect("format row");
    }
    import(&handle, &csv_preview(&handle, &file));
    assert_eq!(
        explicit_save(&csv_preview(&handle, &file)).save_label,
        "Check for changes"
    );
    file.push_str("2026-10-10,Museum tickets,-18.00,006\n");
    assert_eq!(
        explicit_save(&csv_preview(&handle, &file)).save_label,
        "Import 1 new row"
    );
}

#[test]
fn mixed_csv_preview_counts_new_rows_and_explains_existing_matches() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-csv-mixed");
    let account_id = account(&handle, None);
    import(&handle, &csv_preview(&handle, &csv("004", "")));

    let mixed = csv_preview(
        &handle,
        &csv("008", "2026-10-09,Museum tickets,-18.00,005\n"),
    );
    let text = rendered(&mixed);
    let save = explicit_save(&mixed);
    assert_eq!(save.save_label, "Import 1 new row");
    assert!(save.save_enabled, "{text}");
    assert!(
        text.contains("New rows will be added. Existing matches will be checked for changes."),
        "{text}"
    );
    let receipt = import(&handle, &mixed);
    assert!(
        receipt.contains("1 added") && receipt.contains("1 updated"),
        "{receipt}"
    );

    let transactions = read(
        &handle,
        &money_reads::TXN_BY_ACCOUNT,
        &Args::new().text("account", &account_id),
    );
    assert_eq!(transactions.len(), 2);
    assert!(transactions.iter().any(|transaction| {
        read(
            &handle,
            &money_reads::TXN_BY_ID,
            &Args::new().text("id", &transaction.id),
        )
        .first()
        .is_some_and(|txn| txn.check_number.as_deref() == Some("008"))
    }));
}

fn ofx(balance: &str, amount: &str) -> String {
    format!(
        "OFXHEADER:100\nDATA:OFXSGML\nVERSION:102\n<OFX><BANKMSGSRSV1><STMTTRNRS><STMTRS><CURDEF>USD<BANKACCTFROM><ACCTID>1234</BANKACCTFROM><BANKTRANLIST><STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20261008000000<TRNAMT>{amount}<FITID>train-1<NAME>Train fare</STMTTRN></BANKTRANLIST><LEDGERBAL><BALAMT>{balance}<DTASOF>20261031</LEDGERBAL></STMTRS></STMTTRNRS></BANKMSGSRSV1></OFX>"
    )
}

#[test]
fn known_ofx_rows_remain_actionable_for_a_changed_checkpoint() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-ofx-repeat");
    let account_id = account(&handle, Some("1234"));

    import(&handle, &ofx_preview(&handle, &ofx("100.00", "-12.34")));
    let repeated = ofx_preview(&handle, &ofx("101.00", "-13.34"));
    let text = rendered(&repeated);
    assert_eq!(explicit_save(&repeated).save_label, "Check for changes");
    assert!(explicit_save(&repeated).save_enabled, "{text}");
    assert!(
        text.contains("No new rows. Existing matches will be checked for changes."),
        "{text}"
    );
    assert!(import(&handle, &repeated).contains("1 updated"));

    let checkpoints = read(
        &handle,
        &money_reads::CHECKPOINTS,
        &Args::new().text("account", &account_id),
    );
    assert_eq!(checkpoints.len(), 1);
    assert_eq!(checkpoints[0].balance_minor, 10_100);
    let transactions = read(
        &handle,
        &money_reads::TXN_BY_ACCOUNT,
        &Args::new().text("account", &account_id),
    );
    assert_eq!(transactions.len(), 1);
    assert_eq!(transactions[0].amount_minor, -1_334);
}
