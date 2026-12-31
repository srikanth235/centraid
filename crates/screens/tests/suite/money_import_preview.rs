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
    let foot = shown
        .room
        .as_ref()
        .and_then(|room| room.foot.as_ref())
        .expect("preview has a foot action");
    wire::RoomExplicitSave {
        save_label: foot.label.clone(),
        save_selector_id: foot.selector_id.clone(),
        save_enabled: foot.enabled,
        ..Default::default()
    }
}

fn foot_note(shown: &wire::RoomShown) -> String {
    shown
        .room
        .as_ref()
        .map(|room| room.foot_note.clone())
        .unwrap_or_default()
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
        foot_note(&repeated).contains("No new rows. Existing matches will be checked for changes."),
        "{repeated_text}"
    );
    assert!(
        repeated_text.contains("Remember this CSV layout"),
        "the layout option stays available on a repeat: {repeated_text}"
    );
    assert!(import(&handle, &repeated).contains("Everything in"));

    let changed = csv_preview(&handle, &csv("008", ""));
    let changed_text = rendered(&changed);
    assert_eq!(explicit_save(&changed).save_label, "Check for changes");
    assert!(explicit_save(&changed).save_enabled, "{changed_text}");
    assert!(import(&handle, &changed).contains("1 row updated in"));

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
        foot_note(&mixed)
            .contains("New rows will be added. Existing matches will be checked for changes."),
        "{text}"
    );
    let receipt = import(&handle, &mixed);
    assert!(receipt.contains("1 row added to"), "{receipt}");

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
        foot_note(&repeated).contains("No new rows. Existing matches will be checked for changes."),
        "{text}"
    );
    assert!(import(&handle, &repeated).contains("1 row updated in"));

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

fn choice_selector(blocks: &[wire::RoomBlock], label: &str) -> Option<String> {
    blocks.iter().find_map(|block| match block.kind.as_ref() {
        Some(wire::room_block::Kind::Choice(choice)) if choice.label == label => {
            Some(choice.selector_id.clone())
        }
        Some(wire::room_block::Kind::Section(section)) => choice_selector(&section.blocks, label),
        _ => None,
    })
}

fn choose(
    handle: &centraid_core::Handle,
    shown: &wire::RoomShown,
    label: &str,
    option: &str,
    seq: u64,
) -> wire::RoomShown {
    let room = shown.room.as_ref().expect("import page");
    let Some(wire::room::State::Ready(ready)) = room.state.as_ref() else {
        panic!("import page is ready: {}", rendered(shown));
    };
    let selector_id = choice_selector(&ready.blocks, label)
        .unwrap_or_else(|| panic!("a choice named {label}: {}", rendered(shown)));
    last(send_all(
        handle,
        shown.instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id,
            seq,
            value: Some(wire::room_change::Value::Option(option.to_owned())),
        }),
    ))
}

fn two_account_ofx() -> String {
    let statement = |id: &str, name: &str, amount: &str| {
        format!(
            "<STMTTRNRS><STMTRS><CURDEF>USD<BANKACCTFROM><ACCTID>{id}</BANKACCTFROM><BANKTRANLIST><STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20261008000000<TRNAMT>{amount}<FITID>{id}-1<NAME>{name}</STMTTRN></BANKTRANLIST></STMTRS></STMTTRNRS>"
        )
    };
    format!(
        "OFXHEADER:100\nDATA:OFXSGML\nVERSION:102\n<OFX><BANKMSGSRSV1>{}{}</BANKMSGSRSV1></OFX>",
        statement("000094821", "Train fare", "-12.34"),
        statement("000091930", "Coffee", "-3.50"),
    )
}

#[test]
fn a_file_of_accounts_the_vault_does_not_know_lists_what_it_holds_and_the_choice_takes_effect() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-ofx-unmatched");
    let account_id = account(&handle, None);
    let preview = ofx_preview(&handle, &two_account_ofx());
    let text = rendered(&preview);
    assert!(text.contains("This file has two accounts"), "{text}");
    assert!(
        text.contains("Choose which account these statement rows belong to."),
        "{text}"
    );
    assert!(text.contains("Bank account\\n••4821 · USD"), "{text}");
    assert!(text.contains("Bank account\\n••1930 · USD"), "{text}");
    assert_eq!(explicit_save(&preview).save_label, "Review rows");
    assert!(!explicit_save(&preview).save_enabled);

    let chosen = choose(&handle, &preview, "Choose an account", "1", 1);
    let text = rendered(&chosen);
    assert_eq!(
        foot_note(&chosen),
        "No account matches this statement. Choose where it goes.",
        "{text}"
    );

    let into = choose(&handle, &chosen, "Into", &account_id, 2);
    let text = rendered(&into);
    assert!(
        text.contains("Coffee"),
        "the chosen statement's rows: {text}"
    );
    assert!(!text.contains("Train fare"), "{text}");
    assert!(explicit_save(&into).save_enabled, "{text}");
    assert_eq!(explicit_save(&into).save_label, "Import 1 new row");
}

#[test]
fn a_file_of_accounts_the_vault_knows_lists_their_names_and_masks() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-ofx-matched");
    for (title, kind, reference) in [
        ("Everyday Checking", "checking", "4821"),
        ("Rainy Day Savings", "savings", "1930"),
    ] {
        command(
            &handle,
            "account.add",
            json!({ "title": title, "type": kind, "currency": "USD", "external_ref": reference }),
            title,
        );
    }
    let preview = ofx_preview(&handle, &two_account_ofx());
    let text = rendered(&preview);
    assert!(
        text.contains("Everyday Checking\\nChecking ••4821 · USD"),
        "{text}"
    );
    assert!(
        text.contains("Rainy Day Savings\\nSavings ••1930 · USD"),
        "{text}"
    );
    let chosen = choose(&handle, &preview, "Choose an account", "0", 1);
    assert!(explicit_save(&chosen).save_enabled, "{}", rendered(&chosen));
}

#[test]
fn a_file_with_one_known_account_still_lists_the_one_the_vault_does_not_know() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-ofx-partly-matched");
    command(
        &handle,
        "account.add",
        json!({ "title": "Everyday Checking", "type": "checking", "currency": "USD", "external_ref": "4821" }),
        "known",
    );
    let preview = ofx_preview(&handle, &two_account_ofx());
    let text = rendered(&preview);
    assert!(text.contains("This file has two accounts"), "{text}");
    assert!(
        text.contains("Everyday Checking\\nChecking ••4821 · USD"),
        "{text}"
    );
    assert!(text.contains("Bank account\\n••1930 · USD"), "{text}");
    let known = choose(&handle, &preview, "Choose an account", "0", 1);
    assert!(explicit_save(&known).save_enabled, "{}", rendered(&known));
    let unknown = choose(&handle, &known, "Choose an account", "1", 2);
    let text = rendered(&unknown);
    assert_eq!(
        foot_note(&unknown),
        "No account matches this statement. Choose where it goes.",
        "{text}"
    );
    assert!(!explicit_save(&unknown).save_enabled, "{text}");
    assert!(text.contains("\"Choose\""), "{text}");
}

fn after_import(handle: &centraid_core::Handle, preview: &wire::RoomShown) -> wire::RoomShown {
    let save = explicit_save(preview);
    last(send_all(
        handle,
        preview.instance,
        tap(&save.save_selector_id),
    ))
}

#[test]
fn an_import_says_one_sentence_and_undo_takes_the_rows_back() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-csv-done");
    let account_id = account(&handle, None);
    let done = after_import(&handle, &csv_preview(&handle, &csv("004", "")));
    let text = rendered(&done);
    assert!(text.contains("1 row added to"), "{text}");
    assert!(
        text.contains("#csv/done") && text.contains("#csv/undo"),
        "{text}"
    );
    last(send_all(&handle, done.instance, tap("csv/undo")));
    assert!(
        read(
            &handle,
            &money_reads::TXN_BY_ACCOUNT,
            &Args::new().text("account", &account_id),
        )
        .is_empty()
    );
}

#[test]
fn the_same_file_twice_says_no_new_rows_and_offers_no_undo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-csv-twice");
    account(&handle, None);
    after_import(&handle, &csv_preview(&handle, &csv("004", "")));

    let again = csv_preview(&handle, &csv("004", ""));
    let text = rendered(&again);
    assert!(foot_note(&again).contains("No new rows."), "{text}");
    assert!(text.contains("meta=\"CSV · Thu 8 Oct\""), "{text}");
    assert!(text.contains("1 already in"), "{text}");
    assert_eq!(explicit_save(&again).save_label, "Check for changes");

    let unchanged = after_import(&handle, &again);
    let text = rendered(&unchanged);
    assert!(text.contains("No new rows. Everything in"), "{text}");
    assert!(!text.contains("#csv/undo"), "{text}");
}

#[test]
fn ambiguous_dates_ask_and_choose_nothing_for_the_member() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-csv-ambiguous");
    account(&handle, None);
    let asked = csv_preview(
        &handle,
        "Date,Description,Amount\n03/04/2026,Train fare,-12.34\n05/06/2026,Coffee,-3.50\n",
    );
    let text = rendered(&asked);
    assert!(text.contains("Date order"), "{text}");
    assert!(!explicit_save(&asked).save_enabled, "{text}");
    assert!(
        !text.contains("id=\"mdy\" selected") && !text.contains("id=\"dmy\" selected"),
        "no order may be chosen for the member: {text}"
    );
}

#[test]
fn an_import_with_no_account_makes_one_and_goes_on_with_the_same_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-csv-first-account");

    let empty = csv_preview(&handle, &csv("004", ""));
    assert!(!explicit_save(&empty).save_enabled);
    assert_eq!(foot_note(&empty), "Choose an account to import into.");

    for (name, currency, row) in [
        ("Wallet", "INR", "csv/new_account"),
        ("Purse", "EUR", "csv/account"),
    ] {
        let form = last(send_all(
            &handle,
            empty.instance,
            if row == "csv/new_account" {
                tap(row)
            } else {
                wire::room_event::Kind::Change(wire::RoomChange {
                    selector_id: row.to_owned(),
                    seq: 1,
                    value: Some(wire::room_change::Value::Option("new".to_owned())),
                })
            },
        ));
        assert!(
            rendered(&form).contains("New account"),
            "{}",
            rendered(&form)
        );
        send_all(
            &handle,
            form.instance,
            wire::room_event::Kind::Change(wire::RoomChange {
                selector_id: "field/title".to_owned(),
                seq: 1,
                value: Some(wire::room_change::Value::Text(name.to_owned())),
            }),
        );
        let list = last(send_all(&handle, form.instance, tap("field/currency")));
        send_all(&handle, list.instance, tap(&format!("currency/{currency}")));
        let shown = send_all(&handle, form.instance, tap("form/save"));
        let back = shown
            .shown
            .iter()
            .find(|room| room.instance == empty.instance)
            .expect("the import page is drawn again");
        let text = rendered(back);
        assert!(text.contains(name), "{text}");
        assert!(
            text.contains("Train fare"),
            "the file is still loaded: {text}"
        );
        assert!(
            text.contains(currency) || currency == "INR" || text.contains('€'),
            "{text}"
        );
        assert!(explicit_save(back).save_enabled, "{text}");
        assert_eq!(explicit_save(back).save_label, "Import 1 new row");
    }
}

#[test]
fn a_greyed_import_always_says_what_it_waits_for() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-csv-reasons");
    account(&handle, None);
    for (file, reason) in [
        (
            "Date,Description,Amount\n03/04/2026,Train fare,-12.34\n",
            "Choose the date order first.",
        ),
        (
            "Date,Description,Amount\n2026-10-08,Train fare,12.34\n2026-10-09,Tea,3.00\n",
            "Choose which amounts are money out first.",
        ),
        ("Name\nTea\n", "This doesn’t look like a bank statement."),
    ] {
        let shown = csv_preview(&handle, file);
        assert!(!explicit_save(&shown).save_enabled, "{}", rendered(&shown));
        assert_eq!(foot_note(&shown), reason, "{}", rendered(&shown));
    }
}

#[test]
fn a_file_with_other_headings_is_read_as_it_is() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-import-headings");
    account(&handle, None);
    let preview = csv_preview(
        &handle,
        "Posted On,Details,Debit,Credit\n2026-10-08,Train fare,12.34,\n2026-10-09,Refund,,5.00\n",
    );
    let text = rendered(&preview);
    assert!(
        text.contains("-$12.34") && text.contains("+$5.00"),
        "{text}"
    );
    assert!(explicit_save(&preview).save_enabled, "{text}");
}

const UNTOLD: &str = "Tag;Text;Wert\n28.10.2026;Bahn;-12,34\nSumme;Zwischen;-12,34\n29.10.2026;Laden;-5,00\nSumme;Zwischen;-5,00\n";

#[test]
fn a_file_whose_columns_cannot_be_told_apart_asks_and_remembers_the_answer() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-import-columns");
    account(&handle, None);
    let asked = csv_preview(&handle, UNTOLD);
    let text = rendered(&asked);
    assert!(text.contains("Which column holds what?"), "{text}");
    assert!(text.contains("\"Wert\""), "{text}");
    assert!(!explicit_save(&asked).save_enabled, "{text}");
    assert_eq!(foot_note(&asked), "Choose the columns first.");
    assert_eq!(text.matches("\"Choose\"").count(), 3, "{text}");
    let mut shown = asked;
    for (at, (label, column)) in [("Date", "0"), ("Payee", "1"), ("Amount", "2")]
        .into_iter()
        .enumerate()
    {
        shown = choose(&handle, &shown, label, column, at as u64 + 1);
    }
    let text = rendered(&shown);
    assert!(
        text.contains("\"Bahn\"") && text.contains("-$12.34"),
        "{text}"
    );
    assert_eq!(text.matches("Couldn’t read the date").count(), 2, "{text}");
    let shown = set_layout_remembered(&handle, &shown);
    import(&handle, &shown);

    let next = csv_preview(
        &handle,
        "Tag;Text;Wert\n28.11.2026;Miete;-90,00\nSumme;Zwischen;-90,00\n",
    );
    let text = rendered(&next);
    assert!(!text.contains("Which column holds what?"), "{text}");
    assert!(
        text.contains("\"Miete\"") && text.contains("-$90.00"),
        "{text}"
    );
}

#[test]
fn an_empty_file_says_it_is_empty() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-import-empty");
    account(&handle, None);
    let text = rendered(&csv_preview(&handle, ""));
    assert!(
        text.contains("This file is empty. Choose another."),
        "{text}"
    );
    assert!(!text.contains("attachment"), "{text}");
}

#[test]
fn a_file_opens_on_the_account_that_holds_it_and_says_so_in_any_other() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-import-home");
    account(&handle, None);
    let file = csv("101", "2026-10-09,Hotel,-80.00,102\n");
    import(&handle, &csv_preview(&handle, &file));
    let other = command(
        &handle,
        "account.add",
        json!({ "title": "Aaa newest", "type": "checking", "currency": "USD" }),
        "newest",
    )["id"]
        .as_str()
        .expect("account id")
        .to_owned();
    command(
        &handle,
        "transaction.add",
        json!({ "account_id": other, "posted_on": "2026-11-01", "amount": "1.00", "flow": "out", "title": "Tea" }),
        "tea",
    );
    let again = csv_preview(&handle, &file);
    let text = rendered(&again);
    let into = text
        .lines()
        .find(|line| line.contains("option \"Travel\""))
        .expect("the account choice");
    assert!(into.contains("selected"), "{text}");
    assert!(!text.contains("This file is already in"), "{text}");
    let moved = choose(&handle, &again, "Into", &other, 1);
    let text = rendered(&moved);
    assert!(text.contains("This file is already in Travel."), "{text}");
}

#[test]
fn a_statement_with_unreadable_rows_reports_them_on_import_and_retry() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "money-csv-partial");
    let account_id = account(&handle, None);
    let statement = csv(
        "004",
        "2026-10-09,Unpriced,,005\n2026-10-10,Zero,0.00,006\n",
    );
    let preview = csv_preview(&handle, &statement);
    assert!(rendered(&preview).contains("2 can’t be read"));
    let added = import(&handle, &preview);
    assert!(
        added.contains("1 row added") && added.contains("2 can’t be read"),
        "{added}"
    );
    let rows = || {
        read(
            &handle,
            &money_reads::TXN_BY_ACCOUNT,
            &Args::new().text("account", &account_id),
        )
    };
    let first = rows();
    assert_eq!(first.len(), 1);
    let retry = import(&handle, &csv_preview(&handle, &statement));
    assert!(
        retry.contains("already in Travel") && retry.contains("2 can’t be read"),
        "{retry}"
    );
    assert!(!retry.contains("Everything in"));
    assert_eq!(rows(), first);
}
