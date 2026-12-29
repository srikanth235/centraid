//! Historical Locker values stay sealed in storage and cross the Core boundary only after unlock.

use crate::common;

use centraid_core::rooms::RoomCtx;
use centraid_domain::read::{Args, Reader};

const ITEM: &str = "019a1111-1111-7111-8111-dddddddddddd";
// The built-in field's id: `field_id_of(item, key)`, which a write checks it against.
const FIELD: &str = "f28712d3-b58b-8559-8bd6-0208562f996d";
const OTP_FIELD: &str = "03372e39-9f97-82ba-bddd-2c2e959b1304";
const PLAIN_FIELD: &str = "019a1111-1111-7111-8111-cccccccccccc";
const CLEARED_SEALED_FIELD: &str = "019a1111-1111-7111-8111-bbbbbbbbbbbb";
const OLD: &str = "HISTORY-SECRET-OLD-4x9p";
const NEW: &str = "HISTORY-SECRET-NEW-7k2m";
const OLD_OTP: &str = "HISTORY-OTP-OLD-2c6n";
const NEW_OTP: &str = "HISTORY-OTP-NEW-8h3v";

fn earlier_seq_with_fields(
    sample: &common::chat::Sample,
    id: &str,
    fields: &[(&str, &str)],
) -> i64 {
    Reader::open(sample.vault_path())
        .expect("reader opens")
        .run(
            &centraid_domain::apps::entity::EARLIER_VERSIONS,
            &Args::new().text("id", id),
        )
        .expect("history list reads through the typed reader")
        .rows
        .into_iter()
        .find(|revision| {
            let Ok(state) = serde_json::from_str::<serde_json::Value>(&revision.state) else {
                return false;
            };
            fields.iter().all(|(field_id, ciphertext)| {
                state["locker_item_field"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|field| {
                        field["id"].as_str() == Some(field_id)
                            && field["value_sealed"].as_str() == Some(ciphertext)
                    })
            })
        })
        .expect("a prior revision contains the exact expected sealed cells")
        .seq
}

fn revision_head(sample: &common::chat::Sample, id: &str) -> i64 {
    Reader::open(sample.vault_path())
        .expect("reader opens")
        .run(
            &centraid_domain::apps::entity::REVISION_HEAD,
            &Args::new().text("id", id),
        )
        .expect("revision head is read through the typed reader")
        .rows
        .first()
        .expect("aggregate head row")
        .seq
}

#[test]
fn earlier_sealed_value_requires_unlock_and_restore_keeps_ciphertext_fidelity() {
    let sample = common::chat::sample_with_seed(common::seed());
    sample
        .handle
        .locker_unlock()
        .expect("real vault-bound Locker session opens");
    let (old_ciphertext, key_id) = sample
        .handle
        .locker_seal_field(FIELD, OLD)
        .expect("Core seals the original value");
    let (old_otp_ciphertext, otp_key_id) = sample
        .handle
        .locker_seal_field(OTP_FIELD, OLD_OTP)
        .expect("Core seals the original OTP seed");
    common::command(
        &sample.handle,
        "locker.add_item",
        &serde_json::json!({
            "item_id": ITEM,
            "type": "login",
            "title": "History mailbox",
            "fields": [
                {
                    "field_id": FIELD,
                    "field_key": "password",
                    "label": "Password",
                    "kind": "sealed",
                    "value": old_ciphertext,
                    "key_id": key_id
                },
                {
                    "field_id": OTP_FIELD,
                    "field_key": "otp_seed",
                    "label": "Authenticator",
                    "kind": "otp",
                    "value": old_otp_ciphertext,
                    "key_id": otp_key_id
                },
                {
                    "field_id": PLAIN_FIELD,
                    "label": "Reference",
                    "kind": "text",
                    "value": "mail.example"
                },
                {
                    "field_id": CLEARED_SEALED_FIELD,
                    "label": "Cleared sealed field",
                    "kind": "sealed",
                    "value": ""
                }
            ]
        }),
        "history-add-item",
    );

    let (new_ciphertext, new_key_id) = sample
        .handle
        .locker_seal_field(FIELD, NEW)
        .expect("Core seals the replacement value");
    let (new_otp_ciphertext, new_otp_key_id) = sample
        .handle
        .locker_seal_field(OTP_FIELD, NEW_OTP)
        .expect("Core seals the replacement OTP seed");
    common::command(
        &sample.handle,
        "locker.set_field",
        &serde_json::json!({
            "item_id": ITEM,
            "field_id": FIELD,
            "field_key": "password",
            "label": "Password",
            "kind": "sealed",
            "changed": true,
            "value": new_ciphertext,
            "key_id": new_key_id
        }),
        "history-replace-field",
    );
    // History stores the before-state. Capture this real revision before the second field changes
    // so the selected snapshot contains both original sealed cells, not a mixed intermediate one.
    let seq = earlier_seq_with_fields(
        &sample,
        ITEM,
        &[(FIELD, &old_ciphertext), (OTP_FIELD, &old_otp_ciphertext)],
    );
    common::command(
        &sample.handle,
        "locker.set_field",
        &serde_json::json!({
            "item_id": ITEM,
            "field_id": OTP_FIELD,
            "field_key": "otp_seed",
            "label": "Authenticator",
            "kind": "otp",
            "changed": true,
            "value": new_otp_ciphertext,
            "key_id": new_otp_key_id
        }),
        "history-replace-otp",
    );
    assert!(
        seq < revision_head(&sample, ITEM),
        "the selected OLD snapshot precedes the current revision head"
    );

    let preview = sample
        .handle
        .locker_earlier_preview(ITEM, seq, None)
        .expect("Core returns safe historical metadata");
    assert_eq!(preview.title, "History mailbox");
    let preview_password = preview
        .fields
        .iter()
        .find(|field| field.id == FIELD)
        .expect("historical sealed field is listed");
    assert_eq!(preview_password.kind, "sealed");
    assert_eq!(preview_password.value, None);
    assert!(preview_password.revealable);
    assert!(!format!("{preview:?}").contains(OLD));
    assert!(!format!("{preview:?}").contains(NEW));
    let preview_otp = preview
        .fields
        .iter()
        .find(|field| field.id == OTP_FIELD)
        .expect("historical OTP field is listed");
    assert_eq!(preview_otp.kind, "otp");
    assert_eq!(preview_otp.value, None);
    assert!(!preview_otp.revealable);
    assert!(!format!("{preview:?}").contains(OLD_OTP));
    assert!(!format!("{preview:?}").contains(NEW_OTP));
    let preview_plain = preview
        .fields
        .iter()
        .find(|field| field.id == PLAIN_FIELD)
        .expect("plain field metadata is listed");
    assert_eq!(preview_plain.value.as_deref(), Some("mail.example"));
    assert!(!preview_plain.revealable);
    assert!(
        !preview
            .fields
            .iter()
            .any(|field| field.id == CLEARED_SEALED_FIELD)
    );
    assert!(
        sample
            .handle
            .locker_reveal_earlier_field(ITEM, seq, CLEARED_SEALED_FIELD)
            .is_err()
    );
    let historical = sample
        .handle
        .locker_reveal_earlier_field(ITEM, seq, FIELD)
        .expect("unlocked Core reveals the historical value");
    assert_eq!(historical.as_str(), OLD);
    assert!(
        sample
            .handle
            .locker_reveal_earlier_field(ITEM, seq, OTP_FIELD)
            .is_err(),
        "an earlier one-time-code seed is never revealed"
    );
    let current = sample
        .handle
        .locker_reveal_field(ITEM, FIELD)
        .expect("the current live head remains independently readable");
    assert_eq!(current.as_str(), NEW);

    assert!(
        sample.handle.live_state(ITEM).is_err(),
        "an unlocked Locker item is still read only by Locker"
    );

    let unlocked_epoch = sample.handle.locker_epoch();
    sample
        .handle
        .locker_lock()
        .expect("lock invalidates the active epoch");
    assert_ne!(sample.handle.locker_epoch(), unlocked_epoch);
    assert!(
        sample
            .handle
            .locker_reveal_earlier_field(ITEM, seq, FIELD)
            .is_err()
    );
    assert!(
        sample
            .handle
            .locker_earlier_preview(ITEM, seq, None)
            .is_err()
    );
    sample
        .handle
        .locker_unlock()
        .expect("a fresh unlock establishes a new epoch");

    common::command(
        &sample.handle,
        "history.restore_version",
        &serde_json::json!({ "id": ITEM, "seq": seq }),
        "history-restore-original-secret",
    );
    let live = sample
        .handle
        .locker_reveal_field(ITEM, FIELD)
        .expect("restore preserves the original sealed cell");
    assert_eq!(live.as_str(), OLD);
    assert!(
        sample.handle.locker_reveal_field(ITEM, OTP_FIELD).is_err(),
        "a one-time-code seed is never revealed"
    );
    let seed = centraid_core::locker_totp::seed_of(OLD_OTP).expect("the fixture is a seed");
    let code_now = || {
        centraid_core::locker_totp::code_at(&seed, sample.handle.now_ms())
            .expect("a code")
            .code
    };
    let before = code_now();
    let live_code = sample
        .handle
        .locker_otp_code(ITEM, OTP_FIELD)
        .expect("restore preserves the original OTP cell");
    let after = code_now();
    assert!(live_code.code == before || live_code.code == after);
    assert_eq!(live_code.code.len(), 6);
    assert_ne!(live_code.code, OLD_OTP);

    let fields = Reader::open(sample.vault_path())
        .expect("reader opens")
        .run(
            &centraid_domain::apps::locker::FIELDS_OF_ITEM,
            &Args::new().text("item_id", ITEM),
        )
        .expect("typed metadata read succeeds")
        .rows;
    let password = fields
        .iter()
        .find(|field| field.id == FIELD)
        .expect("restored field exists");
    assert_eq!(password.value_text, None);
    assert!(!format!("{fields:?}").contains(OLD));
    assert!(!format!("{fields:?}").contains(NEW));
    let database = std::fs::read(sample.vault_path()).expect("database bytes read");
    assert!(
        !database
            .windows(OLD.len())
            .any(|window| window == OLD.as_bytes())
    );
    assert!(
        !database
            .windows(NEW.len())
            .any(|window| window == NEW.as_bytes())
    );
    assert!(
        !database
            .windows(OLD_OTP.len())
            .any(|window| window == OLD_OTP.as_bytes())
    );
    assert!(
        !database
            .windows(NEW_OTP.len())
            .any(|window| window == NEW_OTP.as_bytes())
    );
}

#[test]
fn historical_reveal_cannot_address_a_passkey_private_key_but_custom_fields_work() {
    const ITEM: &str = "019a2222-2222-7222-8222-dddddddddddd";
    const PASSKEY: &str = "019a2222-2222-7222-8222-eeeeeeeeeeee";
    const CUSTOM: &str = "019a2222-2222-7222-8222-ffffffffffff";
    let sample = common::chat::sample_with_seed(common::seed());
    sample
        .handle
        .locker_unlock()
        .expect("real vault-bound Locker session opens");
    common::command(
        &sample.handle,
        "locker.add_item",
        &serde_json::json!({ "item_id": ITEM, "type": "login", "title": "Passkey" }),
        "history-add-passkey-item",
    );
    let (private_ciphertext, key_id) = sample
        .handle
        .locker_seal_field(PASSKEY, "PRIVATE-KEY-MUST-NEVER-REVEAL-HERE")
        .expect("test ciphertext is bound to the passkey row id");
    common::command(
        &sample.handle,
        "locker.set_passkey",
        &serde_json::json!({
            "item_id": ITEM,
            "passkey_id": PASSKEY,
            "rp_id": "example.test",
            "display_name": "Member",
            "private_key": private_ciphertext,
            "key_id": key_id
        }),
        "history-set-passkey",
    );

    let custom_secret = "CUSTOM-SEALED-FIELD-ON-PASSKEY-5u8z";
    let (custom_ciphertext, custom_key_id) = sample
        .handle
        .locker_seal_field(CUSTOM, custom_secret)
        .expect("custom field is sealed independently");
    common::command(
        &sample.handle,
        "locker.set_field",
        &serde_json::json!({
            "item_id": ITEM,
            "field_id": CUSTOM,
            "label": "Recovery value",
            "kind": "sealed",
            "value": custom_ciphertext,
            "key_id": custom_key_id
        }),
        "history-set-custom-field",
    );
    common::command(
        &sample.handle,
        "locker.edit_item",
        &serde_json::json!({ "item_id": ITEM, "title": "Passkey updated" }),
        "history-touch-passkey-item",
    );

    let seq = earlier_seq_with_fields(&sample, ITEM, &[(CUSTOM, &custom_ciphertext)]);
    let preview = sample
        .handle
        .locker_earlier_preview(ITEM, seq, None)
        .expect("passkey preview exposes only safe metadata");
    assert_eq!(preview.passkeys.len(), 1);
    assert_eq!(preview.passkeys[0].rp_id, "example.test");
    assert!(!format!("{preview:?}").contains("PRIVATE-KEY-MUST-NEVER-REVEAL-HERE"));
    assert!(
        sample
            .handle
            .locker_reveal_earlier_field(ITEM, seq, PASSKEY)
            .is_err(),
        "a passkey row id is not a Locker field id"
    );
    let custom = sample
        .handle
        .locker_reveal_earlier_field(ITEM, seq, CUSTOM)
        .expect("custom sealed fields remain usable on passkey items");
    assert_eq!(custom.as_str(), custom_secret);
    assert!(
        !custom
            .as_str()
            .contains("PRIVATE-KEY-MUST-NEVER-REVEAL-HERE")
    );
    let preview = sample
        .handle
        .locker_earlier_preview(ITEM, seq, None)
        .expect("historical passkey version remains safe to preview");
    assert!(!format!("{preview:?}").contains(custom_secret));
    assert!(!format!("{preview:?}").contains("PRIVATE-KEY-MUST-NEVER-REVEAL-HERE"));
}

#[test]
fn an_earlier_version_says_a_field_that_was_emptied_is_gone() {
    let sample = common::chat::sample_with_seed(common::seed());
    sample.handle.locker_unlock().expect("Locker opens");
    common::command(
        &sample.handle,
        "locker.add_item",
        &serde_json::json!({
            "item_id": ITEM, "type": "login", "title": "Made up",
            "fields": [
                { "field_id": PLAIN_FIELD, "kind": "text", "label": "Branch", "value": "North" },
                { "field_key": "username", "value": "alex" }
            ]
        }),
        "emptied-add",
    );
    common::command(
        &sample.handle,
        "locker.edit_item",
        &serde_json::json!({
            "item_id": ITEM,
            "fields": [{ "field_id": PLAIN_FIELD, "value": "" }]
        }),
        "emptied-edit",
    );
    let preview = sample
        .handle
        .locker_earlier_preview(ITEM, revision_head(&sample, ITEM), None)
        .expect("the earlier version is told");
    let gone: Vec<(&str, bool)> = preview
        .fields
        .iter()
        .map(|field| (field.label.as_str(), field.gone))
        .collect();
    assert!(gone.contains(&("Branch", true)), "{gone:?}");
    assert!(gone.contains(&("Username", false)), "{gone:?}");
}

#[test]
fn no_export_carries_a_passkeys_private_key() {
    const ITEM: &str = "019a3333-3333-7333-8333-dddddddddddd";
    const PASSKEY: &str = "019a3333-3333-7333-8333-eeeeeeeeeeee";
    const PRIVATE: &str = "SYNTHETIC-PASSKEY-KEY";
    let sample = common::chat::sample_with_seed(common::seed());
    sample.handle.locker_unlock().expect("unlocks");
    common::command(
        &sample.handle,
        "locker.add_item",
        &serde_json::json!({ "item_id": ITEM, "type": "login", "title": "Harbour Rail" }),
        "export-add-item",
    );
    let (sealed, key_id) = sample
        .handle
        .locker_seal_field(PASSKEY, PRIVATE)
        .expect("sealed");
    common::command(
        &sample.handle,
        "locker.set_passkey",
        &serde_json::json!({
            "item_id": ITEM, "passkey_id": PASSKEY, "rp_id": "harbour-rail.example",
            "private_key": sealed, "key_id": key_id
        }),
        "export-set-passkey",
    );
    let export = |input: serde_json::Value, key: &str| {
        RoomCtx::command(&*sample.handle, "locker.export", &input, key)
            .expect("exports")
            .output
    };
    let plain = export(
        serde_json::json!({ "confirm": true, "device_passcode": true }),
        "export-plain",
    );
    let locked = export(
        serde_json::json!({ "confirm": true, "device_passcode": true, "passphrase": "synthetic words" }),
        "export-locked",
    );
    let opened =
        centraid_vault::custody::locker_key::open_locker_export("synthetic words", &locked)
            .expect("opens");
    for written in [plain.to_string(), String::from_utf8(opened).expect("text")] {
        assert!(written.contains("harbour-rail.example"));
        for hidden in [PRIVATE, sealed.as_str(), "private_key"] {
            assert!(!written.contains(hidden), "an export carries {hidden}");
        }
    }
}
