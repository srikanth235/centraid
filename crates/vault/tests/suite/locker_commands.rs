//! Locker as an ordinary app that seals (#1214, K): items of all fifteen types, sealed fields, the
//! secrets' age, aliases, passkeys, dated fields, the autofill reads and the stamps.
//!
//! The core's part is played by the test: it holds `K` (a constant written nowhere), seals every
//! secret against the row's id before the command, and the vault takes ciphertext only.

use crate::common;

use centraid_vault::alerts;
use centraid_vault::commands::locker::{self, reads};
use common::locker::{add, id_of, item_id, key_id, plain, seal, secret, world};
use serde_json::{Value, json};

fn rev_count(w: &common::world::World, id: &str) -> i64 {
    w.one("SELECT COUNT(*) FROM revision WHERE entity_id = ?1", &[id])
}

/// A value for a built-in field of any type: a date a date, a secret sealed against its id.
fn fields_of_type(
    w: &common::world::World,
    item: &str,
    item_type: &str,
    alias: &str,
) -> Vec<Value> {
    locker::built_ins(item_type)
        .into_iter()
        .map(|field| match field.kind {
            "sealed" | "otp" => secret(
                w,
                item,
                field.key,
                &format!("SECRET-{}-{item_type}", field.key),
            ),
            "date" if field.key == "expiry" => plain(field.key, "08/27"),
            "date" => plain(field.key, "2031-05-04"),
            "url" => plain(field.key, "https://example.com/login"),
            _ if field.claimed => plain(field.key, alias),
            _ => plain(field.key, &format!("plain {} of a {item_type}", field.key)),
        })
        .collect()
}

#[test]
fn every_type_is_created_edited_trashed_and_restored_with_its_built_in_keys() {
    let w = world("locker_types");
    for (n, item_type) in locker::ITEM_TYPES.iter().enumerate() {
        let item = item_id(&w);
        let fields = fields_of_type(&w, &item, item_type, &format!("alias-{n}"));
        let count = fields.len();
        add(&w, &item, item_type, &format!("A {item_type}"), fields);
        // Raw rows: one per field, a secret as ciphertext with its generation and its age, a plain
        // value as text; nothing of a secret in a plain column.
        assert_eq!(
            w.one::<i64>(
                "SELECT COUNT(*) FROM locker_item_field WHERE item_id = ?1",
                &[&item]
            ),
            i64::try_from(count).unwrap(),
            "{item_type}"
        );
        for field in locker::built_ins(item_type) {
            let (kind, text, sealed, key, set_at): (
                String,
                Option<String>,
                Option<String>,
                Option<String>,
                Option<String>,
            ) = w
                .vault()
                .read(|c| {
                    Ok(c.query_row(
                        "SELECT kind, value_text, value_sealed, key_id, value_set_at
                           FROM locker_item_field WHERE item_id = ?1 AND field_key = ?2",
                        [common::bind_param(&item), common::bind_param(field.key)],
                        |row| {
                            Ok((
                                common::column(row, 0)?,
                                common::column(row, 1)?,
                                common::column(row, 2)?,
                                common::column(row, 3)?,
                                common::column(row, 4)?,
                            ))
                        },
                    )?)
                })
                .unwrap_or_else(|e| panic!("{item_type}.{}: {e}", field.key));
            assert_eq!(kind, field.kind, "{item_type}.{}", field.key);
            if locker::is_sealed_kind(&kind) {
                assert!(
                    sealed.as_deref().is_some_and(|c| c.starts_with("lk1:")),
                    "{}",
                    field.key
                );
                assert_eq!(key.as_deref(), Some(key_id(&w).as_str()));
                assert!(set_at.is_some(), "{} has no age", field.key);
                assert!(text.is_none());
            } else {
                assert!(text.is_some() && sealed.is_none() && key.is_none() && set_at.is_none());
            }
        }

        // Edit: the title, a plain value and a secret that changed, in one save and one version.
        let secrets = locker::secret_keys_of(item_type);
        let before = rev_count(&w, &item);
        let url_id = w.one::<String>(
            "SELECT id FROM locker_item_field WHERE item_id = ?1 AND field_key = 'url' LIMIT 1",
            &[&item],
        );
        let mut edit = vec![
            json!({ "field_id": url_id, "field_key": "url", "value": "https://changed.example/login" }),
        ];
        if let Some(key) = secrets.first() {
            let mut field = secret(&w, &item, key, "A NEW SECRET");
            field["changed"] = json!(true);
            edit.push(field);
        }
        let mut sealed_notes = secret(&w, &item, "notes", "a changed sealed note");
        sealed_notes["changed"] = json!(true);
        edit.push(sealed_notes);
        w.ok(
            "locker.edit_item",
            json!({ "item_id": item, "title": "Renamed", "fields": edit }),
        );
        assert_eq!(
            w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&item]),
            "Renamed"
        );
        assert_eq!(
            w.one::<Option<String>>(
                "SELECT value_text FROM locker_item_field WHERE id = ?1",
                &[&id_of(&item, "notes")]
            ),
            None
        );
        assert!(
            w.one::<String>(
                "SELECT value_sealed FROM locker_item_field WHERE id = ?1",
                &[&id_of(&item, "notes")]
            )
            .starts_with("lk1:")
        );
        assert_eq!(rev_count(&w, &item), before + 1, "one save is one version");

        // Trash and restore are the vault's shared verbs.
        w.ok("entity.trash", json!({ "id": item }));
        assert!(
            w.one::<Option<String>>("SELECT deleted_at FROM entity WHERE id = ?1", &[&item])
                .is_some()
        );
        w.ok("entity.restore", json!({ "id": item }));
        assert!(
            w.one::<Option<String>>("SELECT deleted_at FROM entity WHERE id = ?1", &[&item])
                .is_none()
        );
        assert_eq!(
            w.one::<i64>(
                "SELECT COUNT(*) FROM locker_item_field WHERE item_id = ?1",
                &[&item]
            ),
            i64::try_from(count).unwrap(),
            "{item_type}: the fields survive the trash"
        );
    }
}

#[test]
fn a_secret_must_arrive_sealed_under_the_live_generation_and_a_refusal_never_quotes_it() {
    let w = world("locker_refusals");
    let live = key_id(&w);
    let item = item_id(&w);
    let plaintext = "hunter2-correct-horse";
    // Plaintext, and a bare `lk1:` prefix, are refused; the sentence does not carry the value.
    for value in [plaintext, "lk1:hunter2-correct-horse"] {
        let sentence = w.refused(
            "locker.add_item",
            json!({ "item_id": item, "type": "login", "title": "Bank", "fields": [
                { "field_key": "password", "value": value, "key_id": live }
            ] }),
        );
        assert!(sentence.contains("sealed"), "{sentence}");
        assert!(!sentence.contains("hunter2"), "{sentence}");
    }
    // A stale generation is refused with the repair.
    let sentence = w.refused(
        "locker.add_item",
        json!({ "item_id": item, "type": "login", "title": "Bank", "fields": [
            { "field_key": "password", "value": seal(&w, &id_of(&item, "password"), "x"), "key_id": "stale" }
        ] }),
    );
    assert!(sentence.contains("re-enter this secret"), "{sentence}");
    // No generation named at all.
    assert!(
        w.refused(
            "locker.add_item",
            json!({ "item_id": item, "type": "login", "title": "Bank", "fields": [
                { "field_key": "password", "value": seal(&w, &id_of(&item, "password"), "x") }
            ] }),
        )
        .contains("key generation")
    );
    // A plain field never holds a sealed value.
    let cipher = seal(&w, &id_of(&item, "username"), "x");
    assert!(
        w.refused(
            "locker.add_item",
            json!({ "item_id": item, "type": "login", "title": "Bank", "fields": [plain("username", &cipher)] }),
        )
        .contains("never holds a sealed value")
    );
    // A key that is not the type's, a date that is not one, a kind that cannot change.
    for (field, said) in [
        (plain("cvv", "123"), "not one of the fields of a login"),
        (
            json!({ "label": "Odd", "kind": "date", "value": "tomorrow" }),
            "not a date",
        ),
        (json!({ "label": "Odd" }), "needs a kind"),
        (
            json!({ "field_key": "password", "kind": "text", "value": "x" }),
            "kind cannot change",
        ),
    ] {
        let sentence = w.refused(
            "locker.add_item",
            json!({ "item_id": item, "type": "login", "title": "Bank", "fields": [field] }),
        );
        assert!(sentence.contains(said), "{sentence}");
    }
    // A new sealed custom field carries the id it was sealed against.
    let sentence = w.refused(
        "locker.add_item",
        json!({ "item_id": item, "type": "login", "title": "Bank", "fields": [
            { "label": "Recovery", "kind": "sealed", "value": seal(&w, "x", "x"), "key_id": live }
        ] }),
    );
    assert!(
        sentence.contains("the id it was sealed against"),
        "{sentence}"
    );
    // Nothing was written by any of it, and an item id must be a minted one.
    assert_eq!(w.one::<i64>("SELECT COUNT(*) FROM locker_item", &[]), 0);
    assert!(
        w.refused(
            "locker.add_item",
            json!({ "item_id": "not-minted", "type": "login", "title": "x" })
        )
        .contains("UUIDv7")
    );
    // The same plaintext is nowhere in the file.
    let file = std::fs::read(w.scratch.dir().join("vault.db")).unwrap();
    assert!(
        !file
            .windows(plaintext.len())
            .any(|window| window == plaintext.as_bytes())
    );
}

#[test]
fn a_secrets_age_moves_only_when_its_value_changes_and_a_seed_is_revealable() {
    let w = world("locker_age");
    let item = item_id(&w);
    add(
        &w,
        &item,
        "login",
        "Bank",
        vec![
            plain("username", "me"),
            secret(&w, &item, "password", "first"),
            secret(&w, &item, "otp_seed", "JBSWY3DPEHPK3PXP"),
        ],
    );
    let password = id_of(&item, "password");
    let age = |w: &common::world::World| {
        w.one::<String>(
            "SELECT value_set_at FROM locker_item_field WHERE id = ?1",
            &[&password],
        )
    };
    let first = age(&w);
    // A rename, and a plain edit, do not touch it.
    w.ok(
        "locker.edit_item",
        json!({ "item_id": item, "title": "Bank 2", "fields": [plain("username", "you")] }),
    );
    assert_eq!(age(&w), first);
    // A placeholder leaves the secret alone.
    w.ok(
        "locker.edit_item",
        json!({ "item_id": item, "fields": [{ "field_key": "password", "value": locker::SEALED_PLACEHOLDER }] }),
    );
    assert_eq!(age(&w), first);
    // A new ciphertext must say whether the value changed.
    let again = seal(&w, &password, "first");
    let field = |changed: Option<bool>| {
        let mut field = json!({ "field_key": "password", "value": again, "key_id": key_id(&w) });
        if let Some(changed) = changed {
            field["changed"] = json!(changed);
        }
        field
    };
    assert!(
        w.refused(
            "locker.edit_item",
            json!({ "item_id": item, "fields": [field(None)] })
        )
        .contains("say whether")
    );
    // The same secret sealed again: new ciphertext, the same age.
    w.ok(
        "locker.edit_item",
        json!({ "item_id": item, "fields": [field(Some(false))] }),
    );
    assert_eq!(age(&w), first);
    assert_eq!(
        w.one::<String>(
            "SELECT value_sealed FROM locker_item_field WHERE id = ?1",
            &[&password]
        ),
        again
    );
    // A changed value moves it.
    w.ok(
        "locker.edit_item",
        json!({ "item_id": item, "fields": [{
            "field_key": "password", "value": seal(&w, &password, "second"),
            "key_id": key_id(&w), "changed": true }] }),
    );
    assert_ne!(age(&w), first);

    // Both secrets come out as ciphertext only the core can open: the password through the reveal
    // door, the seed only through the one-time-code door.
    for (key, plaintext) in [("password", "second"), ("otp_seed", "JBSWY3DPEHPK3PXP")] {
        let cell = w
            .vault()
            .locker_sealed_item_cell(&item, key)
            .unwrap()
            .expect("a cell");
        let opened = centraid_vault::custody::decrypt_under_locker_key(
            &common::locker::K,
            cell.key_id.as_deref().unwrap(),
            &id_of(&item, key),
            cell.ciphertext.as_deref().unwrap(),
        )
        .unwrap();
        assert_eq!(opened, plaintext);
        let field_id = id_of(&item, key);
        let (reveal, code) = (
            w.vault()
                .locker_sealed_field_cell(&item, &field_id)
                .unwrap(),
            w.vault().locker_otp_field_cell(&item, &field_id).unwrap(),
        );
        if key == "otp_seed" {
            assert_eq!(reveal, None, "a seed never comes out of the reveal door");
            assert_eq!(code, Some(cell));
        } else {
            assert_eq!(reveal, Some(cell));
            assert_eq!(code, None);
        }
    }
    // A trashed item reveals nothing.
    w.ok("entity.trash", json!({ "id": item }));
    assert!(
        w.vault()
            .locker_sealed_item_cell(&item, "password")
            .unwrap()
            .is_none()
    );
}

#[test]
fn several_urls_an_alias_held_by_one_item_and_one_of_each_single_key() {
    let w = world("locker_aliases");
    let (one, two) = (item_id(&w), item_id(&w));
    add(
        &w,
        &one,
        "login",
        "One",
        vec![
            plain("url", "https://one.example"),
            plain("url", "https://uno.example"),
            plain("alias", "Shared-Name"),
            plain("username", "a"),
        ],
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM locker_item_field WHERE item_id = ?1 AND kind = 'url'",
            &[&one]
        ),
        2
    );
    // Another item may not take the alias, whatever its case; its own may be rewritten.
    let sentence = w.refused(
        "locker.add_item",
        json!({ "item_id": two, "type": "login", "title": "Two", "fields": [plain("alias", "shared-name")] }),
    );
    assert!(
        sentence.contains("already used by another item"),
        "{sentence}"
    );
    let alias_row = w.one::<String>(
        "SELECT id FROM locker_item_field WHERE item_id = ?1 AND claimed = 1",
        &[&one],
    );
    w.ok(
        "locker.edit_item",
        json!({ "item_id": one, "fields": [{ "field_id": alias_row, "value": "Renamed-Alias" }] }),
    );
    // A trashed holder keeps it until purged.
    add(&w, &two, "login", "Two", vec![]);
    w.ok("entity.trash", json!({ "id": one }));
    assert!(
        w.refused(
            "locker.edit_item",
            json!({ "item_id": two, "fields": [plain("alias", "renamed-alias")] }),
        )
        .contains("already used")
    );
    w.ok("entity.purge", json!({ "id": one }));
    w.ok(
        "locker.edit_item",
        json!({ "item_id": two, "fields": [plain("alias", "renamed-alias")] }),
    );
    // A malformed alias is a sentence.
    assert!(
        w.refused(
            "locker.edit_item",
            json!({ "item_id": two, "fields": [plain("alias", "has space")] })
        )
        .contains("an alias is")
    );
    // The file refuses a second single-instance key whatever the command says.
    let two_username = id_of(&two, "username");
    w.ok(
        "locker.edit_item",
        json!({ "item_id": two, "fields": [plain("username", "x")] }),
    );
    let why = w
        .vault()
        .commit(|tx| {
            tx.connection().execute(
                "INSERT INTO locker_item_field (id, item_id, item_type, field_key, single, label, kind, value_text, created_at, updated_at)
                 VALUES (?3, ?1, 'login', 'username', 1, 'Username', 'text', 'y', ?2, ?2)",
                rusqlite::params![
                    common::bind_param(&two),
                    centraid_vault::time::recurrence::parse_instant_ms(common::world::AT)
                        .expect("an instant"),
                    common::bind_id("another")
                ],
            )?;
            Ok(())
        })
        .unwrap_err()
        .to_string();
    assert!(why.contains("UNIQUE"), "{why}");
    assert!(
        w.refused(
            "locker.edit_item",
            json!({ "item_id": two, "fields": [{ "field_id": "other", "field_key": "username", "value": "z" }] }),
        )
        .contains(&two_username)
    );
}

#[test]
fn an_item_holds_several_passkeys_found_by_their_site_and_a_rename_keeps_the_key() {
    let w = world("locker_passkeys");
    let (one, two) = (item_id(&w), item_id(&w));
    add(&w, &one, "login", "One", vec![]);
    add(&w, &two, "login", "Two", vec![]);
    let live = key_id(&w);
    let pk = |w: &common::world::World, item: &str, rp: &str, plaintext: &str| -> String {
        let id = w.mint();
        w.ok(
            "locker.set_passkey",
            json!({ "item_id": item, "passkey_id": id, "rp_id": rp, "display_name": "me",
                    "private_key": seal(w, &id, plaintext), "key_id": live }),
        );
        id
    };
    let a = pk(&w, &one, "bank.example", "KEY-A");
    let b = pk(&w, &one, "mail.example", "KEY-B");
    let c = pk(&w, &two, "bank.example", "KEY-C");
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM locker_item_passkey WHERE item_id = ?1",
            &[&one]
        ),
        2
    );
    let found = w
        .vault()
        .read(|conn| reads::passkeys_for_rp(conn, "bank.example"))
        .unwrap();
    assert_eq!(
        found
            .iter()
            .map(|p| p.passkey_id.clone())
            .collect::<Vec<_>>(),
        {
            let mut ids = vec![a.clone(), c.clone()];
            ids.sort();
            ids
        }
    );
    // The lookup is the site's index.
    let detail = explain(
        &w,
        "SELECT p.id FROM locker_item_passkey p JOIN entity e ON e.id = p.item_id WHERE p.rp_id = ?1 AND e.deleted_at IS NULL",
        "bank.example",
    );
    assert!(detail.contains("locker_item_passkey_by_rp"), "{detail}");
    assert!(
        !detail.contains("SCAN") && !detail.contains("TEMP B-TREE"),
        "{detail}"
    );
    // A rename sends the placeholder and no generation: the key stays sealed under its own.
    let before: (String, String) = w
        .vault()
        .read(|c| {
            Ok(c.query_row(
                "SELECT private_key, key_id FROM locker_item_passkey WHERE id = ?1",
                [common::bind_param(&a)],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    w.ok(
        "locker.set_passkey",
        json!({ "item_id": one, "passkey_id": a, "rp_id": "bank.example", "display_name": "renamed",
                "private_key": locker::SEALED_PLACEHOLDER }),
    );
    let after: (String, String) = w
        .vault()
        .read(|c| {
            Ok(c.query_row(
                "SELECT private_key, key_id FROM locker_item_passkey WHERE id = ?1",
                [common::bind_param(&a)],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!(before, after);
    // The core's door opens it; plaintext is refused on the way in.
    let cell = w
        .vault()
        .locker_sealed_passkey_cell(&one, &a)
        .unwrap()
        .unwrap();
    assert_eq!(
        centraid_vault::custody::decrypt_under_locker_key(
            &common::locker::K,
            cell.key_id.as_deref().unwrap(),
            &a,
            cell.ciphertext.as_deref().unwrap()
        )
        .unwrap(),
        "KEY-A"
    );
    assert!(
        w.vault()
            .locker_sealed_passkey_cell(&two, &a)
            .unwrap()
            .is_none()
    );
    assert!(
        w.refused(
            "locker.set_passkey",
            json!({ "item_id": one, "passkey_id": w.mint(), "rp_id": "x.example", "private_key": "plain", "key_id": live }),
        )
        .contains("sealed")
    );
    // A key with no id to be bound to is refused; so is a passkey of another item's id.
    assert!(
        w.refused(
            "locker.set_passkey",
            json!({ "item_id": one, "rp_id": "x.example", "private_key": seal(&w, "q", "q"), "key_id": live }),
        )
        .contains("id its key was sealed against")
    );
    w.ok(
        "locker.remove_passkey",
        json!({ "item_id": one, "passkey_id": b }),
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM locker_item_passkey WHERE item_id = ?1",
            &[&one]
        ),
        1
    );
    assert!(
        w.refused(
            "locker.remove_passkey",
            json!({ "item_id": two, "passkey_id": a })
        )
        .contains("not one of")
    );
}

#[test]
fn passkey_metadata_round_trips_and_duplicate_rp_credential_id_is_refused() {
    let w = world("locker_passkey_meta");
    let (one, two) = (item_id(&w), item_id(&w));
    add(&w, &one, "login", "One", vec![]);
    add(&w, &two, "login", "Two", vec![]);
    let live = key_id(&w);
    let pk1 = w.mint();
    w.ok(
        "locker.set_passkey",
        json!({
            "item_id": one,
            "passkey_id": pk1,
            "rp_id": "bank.example",
            "rp_name": "Example Bank",
            "user_handle": "uid-1",
            "user_name": "ada@bank.example",
            "display_name": "Ada Lovelace",
            "credential_id": "cred-123",
            "algorithm": "ES256",
            "sign_count": 7,
            "private_key": seal(&w, &pk1, "KEY-1"),
            "key_id": live
        }),
    );
    let found = w
        .vault()
        .read(|conn| reads::passkeys_for_rp(conn, "bank.example"))
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].rp_name.as_deref(), Some("Example Bank"));
    assert_eq!(found[0].user_name.as_deref(), Some("ada@bank.example"));
    assert_eq!(found[0].sign_count, 7);

    // Updating display_name preserves omitted metadata including sign_count.
    w.ok(
        "locker.set_passkey",
        json!({
            "item_id": one,
            "passkey_id": pk1,
            "rp_id": "bank.example",
            "display_name": "Ada L."
        }),
    );
    let updated = w
        .vault()
        .read(|conn| reads::passkeys_for_rp(conn, "bank.example"))
        .unwrap();
    assert_eq!(updated[0].rp_name.as_deref(), Some("Example Bank"));
    assert_eq!(updated[0].user_name.as_deref(), Some("ada@bank.example"));
    assert_eq!(updated[0].display_name.as_deref(), Some("Ada L."));
    assert_eq!(updated[0].sign_count, 7);

    // A second passkey with the same (rp_id, credential_id) is refused cleanly.
    let pk2 = w.mint();
    let sentence = w.refused(
        "locker.set_passkey",
        json!({
            "item_id": two,
            "passkey_id": pk2,
            "rp_id": "bank.example",
            "credential_id": "cred-123"
        }),
    );
    assert!(
        sentence.contains("already exists for this site"),
        "{sentence}"
    );
}

fn explain(w: &common::world::World, sql: &str, bind: &str) -> String {
    explain_rows(w, sql, &[bind.to_owned()])
}

fn explain_rows(w: &common::world::World, sql: &str, binds: &[String]) -> String {
    w.vault()
        .read(|c| {
            let mut statement = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
            let rows = statement
                .query_map(rusqlite::params_from_iter(binds.iter()), |row| {
                    row.get::<_, String>(3)
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows.join("\n"))
        })
        .unwrap()
}

#[test]
fn a_cards_expiry_is_the_last_day_of_its_month_takes_a_reminder_and_notifies_without_a_value() {
    let w = world("locker_expiry");
    let card = item_id(&w);
    add(
        &w,
        &card,
        "card",
        "Visa",
        vec![
            plain("cardholder", "A Holder"),
            secret(&w, &card, "card_number", "4111111111111111"),
            plain("expiry", "08/27"),
        ],
    );
    let expiry = id_of(&card, "expiry");
    assert_eq!(
        w.one::<String>(
            "SELECT value_text FROM locker_item_field WHERE id = ?1",
            &[&expiry]
        ),
        "2027-08"
    );
    // It reads back as MM/YY.
    let shown = w.vault().read(|c| reads::fields_of(c, &card)).unwrap();
    let view = shown
        .iter()
        .find(|f| f.field_key.as_deref() == Some("expiry"))
        .unwrap();
    assert_eq!(view.display.as_deref(), Some("08/27"));
    assert_eq!(view.value.as_deref(), Some("2027-08"));
    assert!(
        shown.iter().any(|f| f.sealed && f.value.is_none()),
        "a secret is a bit, not a value"
    );
    // The month, the year and a whole date all normalise to YYYY-MM without inventing a day.
    for given in ["8/2027", "2027-08", "2027-08-05"] {
        w.ok(
            "locker.edit_item",
            json!({ "item_id": card, "fields": [plain("expiry", given)] }),
        );
        assert_eq!(
            w.one::<String>(
                "SELECT value_text FROM locker_item_field WHERE id = ?1",
                &[&expiry]
            ),
            "2027-08",
            "{given}"
        );
    }
    // February of a leap and of a common year.
    for (given, last) in [
        ("02/28", "2028-02"),
        ("02/27", "2027-02"),
        ("02/2100", "2100-02"),
    ] {
        w.ok(
            "locker.edit_item",
            json!({ "item_id": card, "fields": [plain("expiry", given)] }),
        );
        assert_eq!(
            w.one::<String>(
                "SELECT value_text FROM locker_item_field WHERE id = ?1",
                &[&expiry]
            ),
            last,
            "{given}"
        );
    }
    assert!(
        w.refused(
            "locker.edit_item",
            json!({ "item_id": card, "fields": [plain("expiry", "13/27")] })
        )
        .contains("not a month and year")
    );
    w.ok(
        "locker.edit_item",
        json!({ "item_id": card, "fields": [plain("expiry", "08/27")] }),
    );

    // It takes a reminder; a text field and a sealed one do not.
    let reminder = w.ok(
        "reminder.add",
        json!({ "entity_id": card, "field_id": expiry, "offset_min": 60 }),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        w.refused(
            "reminder.add",
            json!({ "entity_id": card, "field_id": id_of(&card, "cardholder"), "offset_min": 0 }),
        )
        .contains("“Cardholder” isn’t a date field. Choose a date field.")
    );
    assert!(
        w.refused(
            "reminder.add",
            json!({ "entity_id": card, "field_id": id_of(&card, "card_number"), "offset_min": 0 }),
        )
        .contains("“Card number” isn’t a date field. Choose a date field.")
    );
    // The notification names the item and the field's label, and nothing else.
    let notice = w
        .vault()
        .read(|c| alerts::notice(c, &reminder))
        .unwrap()
        .expect("an alert was written");
    assert_eq!(notice.title, "Visa");
    assert_eq!(notice.what.as_deref(), Some("Expiry"));
    assert_eq!(notice.kind, "locker_item");
    assert_eq!(notice.at.as_deref(), Some("2027-08-31"));
    let said = format!("{notice:?}");
    for value in ["A Holder", "4111", "lk1:", "cardholder"] {
        assert!(
            !said.contains(value),
            "the notice carried `{value}`: {said}"
        );
    }
    // A date field of any other type notifies the same way: a passport's expiry.
    let passport = item_id(&w);
    add(
        &w,
        &passport,
        "passport",
        "Passport",
        vec![plain("expires", "2031-05-04")],
    );
    let r = w.ok(
        "reminder.add",
        json!({ "entity_id": passport, "field_id": id_of(&passport, "expires"), "offset_min": 0 }),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let notice = w.vault().read(|c| alerts::notice(c, &r)).unwrap().unwrap();
    assert_eq!(
        (notice.title.as_str(), notice.what.as_deref()),
        ("Passport", Some("Expires"))
    );
    // Changing the date moves the alert; taking the field away takes the reminder.
    w.ok(
        "locker.remove_field",
        json!({ "item_id": card, "field_id": expiry }),
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM reminder WHERE entity_id = ?1",
            &[&card]
        ),
        0
    );
}

#[test]
fn autofill_finds_the_items_for_a_site_by_the_url_index_and_a_use_is_not_an_edit() {
    let w = world("locker_autofill");
    let (one, two, three) = (item_id(&w), item_id(&w), item_id(&w));
    add(
        &w,
        &one,
        "login",
        "One",
        vec![
            plain("url", "https://Example.com/"),
            plain("url", "https://other.example"),
        ],
    );
    add(&w, &two, "login", "Two", vec![plain("url", "example.com")]);
    add(
        &w,
        &three,
        "membership",
        "Three",
        vec![
            plain("url", "https://example.com"),
            plain("member_number", "x"),
        ],
    );
    let found = |w: &common::world::World, ident: &str| {
        w.vault()
            .read(|c| reads::items_for_identifier(c, ident))
            .unwrap()
    };
    let mut want = vec![one.clone(), two.clone(), three.clone()];
    want.sort();
    assert_eq!(
        found(&w, "https://example.com/login-page-is-not-a-site"),
        want
    );
    assert_eq!(
        found(&w, "https://not-example.com/login"),
        Vec::<String>::new()
    );
    assert_eq!(found(&w, "https://example.com"), want);
    assert_eq!(found(&w, "example.com"), want);
    assert_eq!(found(&w, "HTTPS://EXAMPLE.COM/"), want);
    assert_eq!(found(&w, "https://other.example"), vec![one.clone()]);
    // An app identifier normalises `androidapp://` and cross-matches bare package names.
    w.ok(
        "locker.edit_item",
        json!({ "item_id": two, "fields": [plain("url", "androidapp://com.example.app")] }),
    );
    assert_eq!(found(&w, "androidapp://com.example.app"), vec![two.clone()]);
    assert_eq!(
        found(&w, "ANDROIDAPP://COM.EXAMPLE.APP/"),
        vec![two.clone()]
    );
    assert_eq!(found(&w, "com.example.app"), vec![two.clone()]);
    assert_eq!(found(&w, "https://com.example.app"), Vec::<String>::new());
    // A trashed item is not offered.
    w.ok("entity.trash", json!({ "id": three }));
    assert!(!found(&w, "example.com").contains(&three));
    // The plan: the url index and pattern index, no scan, no sort.
    let candidates = reads::url_candidates("https://example.com");
    let detail = explain_rows(
        &w,
        &reads::items_for_urls_sql(candidates.len()),
        &candidates,
    );
    assert!(detail.contains("locker_item_field_by_url"), "{detail}");
    assert!(
        !detail.contains("SCAN") && !detail.contains("TEMP B-TREE"),
        "{detail}"
    );
    let pattern_detail = explain_rows(&w, reads::ITEMS_FOR_URL_PATTERNS_SQL, &[]);
    assert!(
        pattern_detail.contains("locker_item_field_by_url_pattern"),
        "{pattern_detail}"
    );
    assert!(
        !pattern_detail.contains("SCAN") && !pattern_detail.contains("TEMP B-TREE"),
        "{pattern_detail}"
    );

    // A use stamps the item and nothing else: no version, no `updated_at`.
    let (versions, updated) = (rev_count(&w, &one), w.stamp(&one));
    w.ok("locker.mark_used", json!({ "item_id": one }));
    assert_eq!(rev_count(&w, &one), versions);
    assert_eq!(w.stamp(&one), updated);
    assert!(
        w.one::<Option<String>>(
            "SELECT last_used_at FROM locker_item WHERE id = ?1",
            &[&one]
        )
        .is_some()
    );
    // A code stamps too; an item with no seed has no code.
    assert!(
        w.refused("locker.totp_code", json!({ "item_id": one }))
            .contains("no one-time-code")
    );
    // The unlock stamps live on the key row.
    key_id(&w);
    w.ok("locker.mark_unlock_failed", json!({}));
    w.ok("locker.mark_unlock_failed", json!({}));
    assert_eq!(w.vault().locker_failed_unlocks().unwrap().0, 2);
    assert_eq!(w.ok("locker.mark_unlocked", json!({}))["failed_unlocks"], 2);
    assert_eq!(w.vault().locker_failed_unlocks().unwrap().0, 0);
}

#[test]
fn a_duplicate_takes_plain_fields_and_tags_and_the_cores_re_sealed_secrets_but_not_the_alias() {
    let w = world("locker_duplicate");
    let (source, copy) = (item_id(&w), item_id(&w));
    add(
        &w,
        &source,
        "login",
        "Bank",
        vec![
            plain("username", "me"),
            plain("alias", "bank-alias"),
            secret(&w, &source, "password", "old-secret"),
        ],
    );
    w.ok("tag.add", json!({ "id": source, "label": "money" }));
    w.ok("flag.set", json!({ "id": source, "flag": "starred" }));
    let out = w.ok(
        "locker.duplicate_item",
        json!({ "item_id": source, "new_item_id": copy, "fields": [secret(&w, &copy, "password", "old-secret")] }),
    );
    assert_eq!(out["title"], "Bank copy");
    assert_eq!(
        w.one::<String>(
            "SELECT value_text FROM locker_item_field WHERE id = ?1",
            &[&id_of(&copy, "username")]
        ),
        "me"
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM locker_item_field WHERE item_id = ?1 AND claimed = 1",
            &[&copy]
        ),
        0
    );
    let cell = w
        .vault()
        .locker_sealed_item_cell(&copy, "password")
        .unwrap()
        .unwrap();
    assert!(
        centraid_vault::custody::decrypt_under_locker_key(
            &common::locker::K,
            cell.key_id.as_deref().unwrap(),
            &id_of(&copy, "password"),
            cell.ciphertext.as_deref().unwrap()
        )
        .is_ok()
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM edge WHERE from_id = ?1 AND rel = 'tagged'",
            &[&copy]
        ),
        1
    );
    assert!(
        w.one::<Option<String>>("SELECT starred_at FROM entity WHERE id = ?1", &[&copy])
            .is_none()
    );
    // The source's cipher is bound to the source's row, so the copy cannot be handed it.
    let moved = w
        .vault()
        .locker_sealed_item_cell(&source, "password")
        .unwrap()
        .unwrap();
    let other = item_id(&w);
    add(&w, &other, "login", "Other", vec![]);
    w.ok(
        "locker.edit_item",
        json!({ "item_id": other, "fields": [{ "field_key": "password", "value": moved.ciphertext, "key_id": moved.key_id }] }),
    );
    let stolen = w
        .vault()
        .locker_sealed_item_cell(&other, "password")
        .unwrap()
        .unwrap();
    assert!(
        centraid_vault::custody::decrypt_under_locker_key(
            &common::locker::K,
            stolen.key_id.as_deref().unwrap(),
            &id_of(&other, "password"),
            stolen.ciphertext.as_deref().unwrap()
        )
        .is_err(),
        "a ciphertext moved to another row does not open there"
    );
    // The counts partition the items.
    let counts = w.ok("locker.counts", json!({}));
    assert_eq!(counts["live"], 3);
    assert_eq!(counts["trashed"], 0);
}

#[test]
fn an_items_type_can_change_and_a_field_the_new_type_lacks_stays_as_an_extra_field() {
    let w = world("locker_retype");
    let item = item_id(&w);
    add(
        &w,
        &item,
        "login",
        "Shared",
        vec![
            plain("username", "me@example.com"),
            secret(&w, &item, "password", "SECRET-ONE"),
        ],
    );
    let before = rev_count(&w, &item);
    w.ok(
        "locker.edit_item",
        json!({ "item_id": item, "type": "wifi" }),
    );
    assert_eq!(
        w.one::<String>("SELECT type FROM locker_item WHERE id = ?1", &[&item]),
        "wifi"
    );
    assert_eq!(rev_count(&w, &item), before + 1, "one save, one version");
    for key in ["username", "password"] {
        let (single, text): (i64, Option<String>) = w
            .vault()
            .read(|c| {
                Ok(c.query_row(
                    "SELECT single, value_text FROM locker_item_field
                      WHERE item_id = ?1 AND lower(label) = ?2",
                    [common::bind_param(&item), common::bind_param(key)],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?)
            })
            .unwrap_or_else(|e| panic!("{key}: {e}"));
        let in_wifi = locker::built_ins("wifi").iter().any(|f| f.key == key);
        assert_eq!(
            single == 1,
            in_wifi,
            "{key} is single only where the type defines it"
        );
        if key == "username" {
            assert_eq!(text.as_deref(), Some("me@example.com"), "the value stays");
        }
    }
    assert!(
        w.refused(
            "locker.edit_item",
            json!({ "item_id": item, "type": "spaceship" })
        )
        .contains("spaceship")
    );
}

#[test]
fn a_custom_field_cannot_take_the_id_another_items_built_in_field_would_have() {
    let w = world("locker_foreign_field_id");
    let (a, b) = (item_id(&w), item_id(&w));
    add(&w, &a, "login", "A", vec![]);
    add(&w, &b, "login", "B", vec![]);
    let taken = id_of(&b, "password");
    let sentence = w.refused(
        "locker.edit_item",
        json!({ "item_id": a, "fields": [{ "field_id": taken, "label": "Mine", "kind": "text", "value": "x" }] }),
    );
    assert!(sentence.contains("id"), "{sentence}");
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM locker_item_field WHERE id = ?1",
            &[&taken]
        ),
        0
    );
}

#[test]
fn a_passkeys_private_key_is_held_to_the_budget_of_every_other_sealed_value() {
    let w = world("locker_passkey_budget");
    let item = item_id(&w);
    add(&w, &item, "login", "One", vec![]);
    let id = w.mint();
    let oversized = seal(&w, &id, &"k".repeat(200 * 1024));
    let sentence = w.refused(
        "locker.set_passkey",
        json!({ "item_id": item, "passkey_id": id, "rp_id": "bank.example",
                "private_key": oversized, "key_id": key_id(&w) }),
    );
    assert!(sentence.contains("That’s too long."), "{sentence}");
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM locker_item_passkey WHERE id = ?1",
            &[&id]
        ),
        0
    );
}

#[test]
fn url_match_modes_and_androidapp_cross_matching_work_and_invalid_rules_are_refused() {
    let w = world("locker_match_modes");
    let found = |ident: &str| {
        w.vault()
            .read(|c| reads::items_for_identifier(c, ident))
            .unwrap()
    };

    let domain_item = item_id(&w);
    let host_item = item_id(&w);
    let host_port_item = item_id(&w);
    let starts_item = item_id(&w);
    let exact_item = item_id(&w);
    let regex_item = item_id(&w);
    let never_item = item_id(&w);
    let app_item = item_id(&w);
    let bare_app_item = item_id(&w);

    add(
        &w,
        &domain_item,
        "login",
        "Domain",
        vec![json!({ "field_key": "url", "value": "https://example.com", "match_mode": "domain" })],
    );
    add(
        &w,
        &host_item,
        "login",
        "Host",
        vec![
            json!({ "field_key": "url", "value": "https://sub.example.com", "match_mode": "host" }),
        ],
    );
    add(
        &w,
        &host_port_item,
        "login",
        "HostPort",
        vec![
            json!({ "field_key": "url", "value": "https://sub.example.com:8443", "match_mode": "host" }),
        ],
    );
    add(
        &w,
        &starts_item,
        "login",
        "StartsWith",
        vec![
            json!({ "field_key": "url", "value": "https://example.com/app/", "match_mode": "starts_with" }),
        ],
    );
    add(
        &w,
        &exact_item,
        "login",
        "Exact",
        vec![
            json!({ "field_key": "url", "value": "https://example.com/login", "match_mode": "exact" }),
        ],
    );
    add(
        &w,
        &regex_item,
        "login",
        "Regex",
        vec![
            json!({ "field_key": "url", "value": r"^https://[a-z]+\.example\.org/auth$", "match_mode": "regex" }),
        ],
    );
    add(
        &w,
        &never_item,
        "login",
        "Never",
        vec![
            json!({ "field_key": "url", "value": "https://never.example", "match_mode": "never" }),
        ],
    );
    add(
        &w,
        &app_item,
        "login",
        "App",
        vec![plain("url", "androidapp://org.centraid.app")],
    );
    add(
        &w,
        &bare_app_item,
        "login",
        "BareApp",
        vec![plain("url", "org.centraid.bare")],
    );

    // `domain` matches subdomains; `host` matches only exact host+port; `starts_with` matches prefix.
    let mut sub_hits = found("https://sub.example.com/other");
    let mut sub_want = vec![domain_item.clone(), host_item.clone()];
    sub_want.sort();
    assert_eq!(sub_hits, sub_want);

    assert_eq!(
        found("https://other.example.com/page"),
        vec![domain_item.clone()]
    );
    assert_eq!(found("https://sub.example.com:8443/panel"), {
        let mut want = vec![domain_item.clone(), host_port_item.clone()];
        want.sort();
        want
    });

    sub_hits = found("https://example.com/app/settings");
    let mut app_want = vec![domain_item.clone(), starts_item.clone()];
    app_want.sort();
    assert_eq!(sub_hits, app_want);

    assert_eq!(found("https://example.com/login"), {
        let mut want = vec![domain_item.clone(), exact_item.clone()];
        want.sort();
        want
    });
    assert!(!found("http://example.com/login").contains(&exact_item));
    assert!(!found("https://example.com/login?next=/").contains(&exact_item));

    assert_eq!(
        found("https://portal.example.org/auth"),
        vec![regex_item.clone()]
    );
    assert_eq!(
        found("https://portal.example.org/other"),
        Vec::<String>::new()
    );
    assert_eq!(found("https://never.example"), Vec::<String>::new());

    // Public suffix isolation: `a.example.co.uk` matches `example.co.uk`, never `other.co.uk`.
    let uk_item = item_id(&w);
    add(
        &w,
        &uk_item,
        "login",
        "UK",
        vec![
            json!({ "field_key": "url", "value": "https://example.co.uk", "match_mode": "domain" }),
        ],
    );
    assert_eq!(found("https://a.example.co.uk/home"), vec![uk_item]);
    assert_eq!(found("https://other.co.uk/home"), Vec::<String>::new());

    // `androidapp://` normalization and bare package cross-matching.
    assert_eq!(
        found("androidapp://org.centraid.app"),
        vec![app_item.clone()]
    );
    assert_eq!(
        found("ANDROIDAPP://org.centraid.app/"),
        vec![app_item.clone()]
    );
    assert_eq!(found("org.centraid.app"), vec![app_item.clone()]);
    assert_eq!(
        found("androidapp://org.centraid.bare"),
        vec![bare_app_item.clone()]
    );

    // Readback via `reads::fields_of` and clearing `match_mode` via `locker.set_field`.
    let fields = w.vault().read(|c| reads::fields_of(c, &host_item)).unwrap();
    let url_field = fields.iter().find(|f| f.kind == "url").unwrap();
    assert_eq!(url_field.match_mode.as_deref(), Some("host"));
    w.ok(
        "locker.set_field",
        json!({ "item_id": host_item, "field_id": url_field.field_id, "match_mode": null }),
    );
    let cleared = w.vault().read(|c| reads::fields_of(c, &host_item)).unwrap();
    assert_eq!(
        cleared.iter().find(|f| f.kind == "url").unwrap().match_mode,
        None
    );

    // Non-url fields refuse `match_mode`; invalid regex is refused.
    assert!(
        w.refused(
            "locker.set_field",
            json!({ "item_id": host_item, "field_key": "username", "value": "alice", "match_mode": "exact" }),
        )
        .contains("only a website or app address field can have a match rule")
    );
    assert!(
        w.refused(
            "locker.set_field",
            json!({ "item_id": host_item, "field_key": "url", "value": "[unclosed", "match_mode": "regex" }),
        )
        .contains("not valid")
    );
}

#[test]
fn reprompt_round_trips_through_add_edit_duplicate_and_export() {
    let w = world("locker_reprompt");
    let item = item_id(&w);
    w.ok(
        "locker.add_item",
        json!({
            "item_id": item,
            "type": "login",
            "title": "Vaulted",
            "reprompt": true,
            "fields": [
                plain("username", "me"),
                secret(&w, &item, "password", "s3cret"),
                { "field_key": "url", "value": "https://vaulted.example", "match_mode": "host" }
            ]
        }),
    );
    assert_eq!(
        w.one::<i64>("SELECT reprompt FROM locker_item WHERE id = ?1", &[&item]),
        1
    );

    let copy = item_id(&w);
    w.ok(
        "locker.duplicate_item",
        json!({
            "item_id": item,
            "new_item_id": copy,
            "fields": [secret(&w, &copy, "password", "s3cret")]
        }),
    );
    assert_eq!(
        w.one::<i64>("SELECT reprompt FROM locker_item WHERE id = ?1", &[&copy]),
        1
    );
    let copy_fields = w.vault().read(|c| reads::fields_of(c, &copy)).unwrap();
    assert_eq!(
        copy_fields
            .iter()
            .find(|f| f.field_key.as_deref() == Some("url"))
            .and_then(|f| f.match_mode.as_deref()),
        Some("host")
    );

    w.ok(
        "locker.edit_item",
        json!({ "item_id": copy, "reprompt": false }),
    );
    assert_eq!(
        w.one::<i64>("SELECT reprompt FROM locker_item WHERE id = ?1", &[&copy]),
        0
    );

    let exported = w.ok(
        "locker.export",
        json!({ "confirm": true, "device_passcode": true }),
    );
    let items = exported["items"].as_array().unwrap();
    let exported_orig = items.iter().find(|i| i["item_id"] == item).unwrap();
    let exported_copy = items.iter().find(|i| i["item_id"] == copy).unwrap();
    assert_eq!(exported_orig["reprompt"], true);
    assert_eq!(exported_copy["reprompt"], false);
    let url_export = exported_orig["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["field_key"] == "url")
        .unwrap();
    assert_eq!(url_export["match_mode"], "host");
}

#[test]
fn card_valid_from_normalises_to_month_precision_and_new_builtin_fields_store_cleanly() {
    let w = world("locker_new_builtins");
    let card = item_id(&w);
    add(
        &w,
        &card,
        "card",
        "Corp Card",
        vec![
            plain("valid_from", "01/25"),
            plain("expiry", "12/28"),
            plain("issuing_bank", "First Bank"),
            plain("billing_address", "1 Main St"),
            secret(&w, &card, "pin", "4321"),
        ],
    );
    let card_fields = w.vault().read(|c| reads::fields_of(c, &card)).unwrap();
    let valid_from = card_fields
        .iter()
        .find(|f| f.field_key.as_deref() == Some("valid_from"))
        .unwrap();
    assert_eq!(valid_from.value.as_deref(), Some("2025-01"));
    assert_eq!(valid_from.display.as_deref(), Some("01/25"));

    let wifi = item_id(&w);
    add(
        &w,
        &wifi,
        "wifi",
        "Home Wi-Fi",
        vec![
            plain("network", "HomeNet"),
            secret(&w, &wifi, "password", "wifi-pw"),
            plain("security", "WPA3"),
            plain("admin_username", "admin"),
            secret(&w, &wifi, "admin_password", "router-pw"),
        ],
    );
    let admin_pw = w
        .vault()
        .locker_sealed_item_cell(&wifi, "admin_password")
        .unwrap()
        .unwrap();
    assert_eq!(
        centraid_vault::custody::decrypt_under_locker_key(
            &common::locker::K,
            admin_pw.key_id.as_deref().unwrap(),
            &id_of(&wifi, "admin_password"),
            admin_pw.ciphertext.as_deref().unwrap(),
        )
        .unwrap(),
        "router-pw"
    );
}

#[test]
fn password_history_on_add_item_writes_pre_birth_revisions_and_readback_works() {
    let w = world("locker_pw_history");
    let item = item_id(&w);
    let live = key_id(&w);
    let pwd_id = id_of(&item, "password");

    w.ok(
        "locker.add_item",
        json!({
            "item_id": item,
            "type": "login",
            "title": "Imported Login",
            "fields": [
                plain("username", "ada"),
                secret(&w, &item, "password", "current-pw")
            ],
            "password_history": [
                {
                    "value": seal(&w, &pwd_id, "old-pw-1"),
                    "key_id": live,
                    "last_used_at": "2024-01-15T10:00:00Z"
                },
                {
                    "value": seal(&w, &pwd_id, "old-pw-2"),
                    "key_id": live,
                    "last_used_at": "2025-02-20T12:00:00Z"
                }
            ]
        }),
    );

    assert_eq!(rev_count(&w, &item), 2);
    assert_eq!(
        w.one::<i64>("SELECT edit_version FROM entity WHERE id = ?1", &[&item]),
        2
    );
    assert_eq!(
        w.strings(
            "SELECT cause FROM revision WHERE entity_id = ?1 ORDER BY seq",
            &[&item]
        ),
        ["locker.import_history", "locker.import_history"]
    );

    for (seq, expected) in [(1, "old-pw-1"), (2, "old-pw-2")] {
        let cell = w
            .vault()
            .locker_sealed_earlier_cell(&item, seq, &pwd_id)
            .unwrap()
            .expect("earlier password cell");
        let plaintext = centraid_vault::custody::decrypt_under_locker_key(
            &common::locker::K,
            cell.key_id.as_deref().unwrap(),
            &pwd_id,
            cell.ciphertext.as_deref().unwrap(),
        )
        .unwrap();
        assert_eq!(plaintext, expected);
    }

    let earlier = w
        .vault()
        .read(|c| centraid_vault::history::earlier_versions(c, &item, None, 10))
        .unwrap();
    assert_eq!(earlier.versions.len(), 2);
    assert_eq!(earlier.versions[0].seq, 2);
    assert_eq!(earlier.versions[0].cause, "locker.import_history");
    assert_eq!(earlier.versions[1].seq, 1);

    // Subsequent edit with expected_rev = 2 succeeds and preserves current-pw as seq = 3.
    w.ok(
        "locker.edit_item",
        json!({
            "item_id": item,
            "expected_rev": 2,
            "fields": [{
                "field_key": "password",
                "value": seal(&w, &pwd_id, "newest-pw"),
                "key_id": live,
                "changed": true
            }]
        }),
    );
    assert_eq!(rev_count(&w, &item), 3);
    assert_eq!(
        w.one::<i64>("SELECT edit_version FROM entity WHERE id = ?1", &[&item]),
        3
    );
    let seq3 = w
        .vault()
        .locker_sealed_earlier_cell(&item, 3, &pwd_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        centraid_vault::custody::decrypt_under_locker_key(
            &common::locker::K,
            seq3.key_id.as_deref().unwrap(),
            &pwd_id,
            seq3.ciphertext.as_deref().unwrap(),
        )
        .unwrap(),
        "current-pw"
    );

    // Refusals: plaintext is never quoted; non-password item types cannot carry password history.
    let bad = item_id(&w);
    let plaintext = "plaintext-history-secret";
    let sentence = w.refused(
        "locker.add_item",
        json!({
            "item_id": bad,
            "type": "login",
            "title": "Bad",
            "password_history": [{ "value": plaintext, "key_id": live }]
        }),
    );
    assert!(sentence.contains("sealed"), "{sentence}");
    assert!(!sentence.contains(plaintext), "{sentence}");

    let card = item_id(&w);
    let card_refusal = w.refused(
        "locker.add_item",
        json!({
            "item_id": card,
            "type": "card",
            "title": "Card",
            "password_history": [{ "value": seal(&w, &id_of(&card, "password"), "x"), "key_id": live }]
        }),
    );
    assert!(card_refusal.contains("password field"), "{card_refusal}");
}

#[test]
fn a_file_of_items_is_added_in_one_commit_and_one_refused_item_is_left_out() {
    let w = world("locker_import");
    let (login, card, bad) = (item_id(&w), item_id(&w), item_id(&w));
    let live = key_id(&w);
    let plaintext = "MADE-UP-PLAIN";
    let done = w.ok(
        "locker.import",
        json!({
            "arrived_via": "csv",
            "arrived_label": "passwords.csv",
            "items": [
                {
                    "item_id": login, "type": "login", "title": "Made up", "starred": true,
                    "fields": [plain("username", "ada"), secret(&w, &login, "password", "one")],
                    "password_history": [
                        { "value": seal(&w, &id_of(&login, "password"), "older"), "key_id": live }
                    ]
                },
                {
                    "item_id": bad, "type": "login", "title": "Unsealed",
                    "fields": [{ "field_key": "password", "value": plaintext, "key_id": live }]
                },
                { "item_id": card, "type": "card", "title": "Travel", "reprompt": true }
            ]
        }),
    );
    assert_eq!(done["created_ids"], json!([login, card]));
    assert_eq!(done["left_out"], json!([1]));
    assert_eq!(
        w.strings(
            "SELECT title FROM entity WHERE kind = 'locker_item' AND starred_at IS NOT NULL",
            &[]
        ),
        ["Made up"]
    );
    assert_eq!(rev_count(&w, &login), 1);

    let again = w.refused(
        "locker.import",
        json!({ "items": [{ "item_id": login, "type": "login", "title": "Twice" }] }),
    );
    assert!(again.contains("already in this vault"), "{again}");
    let fresh = item_id(&w);
    let twice = w.refused(
        "locker.import",
        json!({ "items": [
            { "item_id": fresh, "type": "login", "title": "A" },
            { "item_id": fresh, "type": "login", "title": "B" }
        ] }),
    );
    assert!(!twice.contains(plaintext), "{twice}");
}
