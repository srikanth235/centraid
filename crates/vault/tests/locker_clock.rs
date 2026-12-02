//! The file holds Locker's own rules (#1214, I2 to I7), each by a raw row the database itself
//! refuses (a good row of the same shape is taken first, so a refusal is the rule's and not a
//! typo's), and every Locker table stamps the vault's injected clock, never the host's.

mod common;

use common::locker::{add, id_of, item_id, key_id, plain, secret, world};
use serde_json::json;

const AT: &str = "2026-03-01T09:00:00.000Z";

fn raw(w: &common::world::World, sql: &str) -> Result<(), String> {
    w.vault()
        .commit(|tx| {
            tx.connection().execute_batch(&common::blob_ids(sql))?;
            Ok(())
        })
        .map(|_| ())
        .map_err(|error| error.to_string())
}

fn takes(w: &common::world::World, sql: &str) {
    raw(w, sql).unwrap_or_else(|why| panic!("a good row was refused: {sql}\n{why}"));
}

fn refuses(w: &common::world::World, sql: &str, rule: &str, expected: &str) {
    match raw(w, sql) {
        Ok(()) => panic!("the database took what it should refuse ({rule}): {sql}"),
        Err(why) => {
            assert!(
                why.contains(expected),
                "`{sql}` refused for `{why}`, not the expected `{expected}` rule ({rule})"
            );
        }
    }
}

#[test]
fn the_file_refuses_what_the_commands_say_in_a_sentence() {
    let w = world("locker_rules");
    let item = item_id(&w);
    add(&w, &item, "login", "Bank", vec![]);
    let live = key_id(&w);
    let field = |id: &str, extra_cols: &str, extra_vals: &str, kind: &str| {
        format!(
            "INSERT INTO locker_item_field (id, item_id, item_type, label, kind, created_at, updated_at{extra_cols})
             VALUES ('{id}', '{item}', 'login', 'L', '{kind}', '{AT}', '{AT}'{extra_vals});"
        )
    };
    let sealed = ", value_sealed, key_id, value_set_at";
    let sealed_vals = format!(", 'lk1:x', '{live}', '{AT}'");
    // Good rows of every shape.
    takes(&w, &field("ok-text", ", value_text", ", 'x'", "text"));
    takes(
        &w,
        &field("ok-url", ", value_text", ", 'https://x.example'", "url"),
    );
    takes(
        &w,
        &field("ok-date", ", value_text", ", '2031-05-04'", "date"),
    );
    takes(&w, &field("ok-sealed", sealed, &sealed_vals, "sealed"));
    takes(&w, &field("ok-otp", sealed, &sealed_vals, "otp"));
    // A sealed kind holds a sealed value, a generation and an age; a plain kind holds none.
    refuses(
        &w,
        &field("b1", "", "", "sealed"),
        "a sealed field has a sealed value",
        "value_sealed IS NOT NULL",
    );
    refuses(
        &w,
        &field("b2", ", value_sealed", ", 'lk1:x'", "text"),
        "a plain field holds no sealed value",
        "value_sealed IS NOT NULL",
    );
    refuses(
        &w,
        &field(
            "b3",
            ", value_text, key_id",
            &format!(", 'x', '{live}'"),
            "text",
        ),
        "a plain field names no key",
        "key_id IS NOT NULL",
    );
    refuses(
        &w,
        &field("b4", ", value_text", ", 'x'", "sealed"),
        "a sealed field holds no plain text",
        "kind IN ('sealed','otp','file')",
    );
    refuses(
        &w,
        &field(
            "b5",
            ", value_sealed, key_id",
            &format!(", 'lk1:x', '{live}'"),
            "sealed",
        ),
        "a secret has an age",
        "value_set_at IS NOT NULL",
    );
    refuses(
        &w,
        &field(
            "b6",
            ", value_sealed, key_id, value_set_at",
            &format!(", 'lk1:x', 'nokey', '{AT}'"),
            "sealed",
        ),
        "its generation is the vault's",
        "FOREIGN KEY constraint failed",
    );
    // A file holds bytes, a sealed name and a generation; nothing else has a blob.
    refuses(
        &w,
        &field("b7", sealed, &sealed_vals, "file"),
        "a file has bytes",
        "value_blob IS NOT NULL",
    );
    refuses(
        &w,
        &field(
            "b8",
            ", value_text, value_blob",
            ", 'x', x'0000000000000000000000000000000000000000000000000000000000000000'",
            "text",
        ),
        "only a file names bytes",
        "kind = 'file'",
    );
    // A date is a date; a single key needs its key; a claimed value is text.
    refuses(
        &w,
        &field("b9", ", value_text", ", 'tomorrow'", "date"),
        "a date is a date",
        "date(value_text) IS value_text",
    );
    refuses(
        &w,
        &field("b10", ", single", ", 1", "text"),
        "a single field has a key",
        "single = 0 OR field_key IS NOT NULL",
    );
    refuses(
        &w,
        &field("b11", ", claimed, value_text", ", 1, 'x'", "url"),
        "an alias is text",
        "claimed = 0 OR (kind = 'text' AND value_text IS NOT NULL)",
    );
    // One single key per item; one holder per alias, whatever its case.
    takes(
        &w,
        &field(
            "s1",
            ", field_key, single, value_text",
            ", 'username', 1, 'a'",
            "text",
        ),
    );
    refuses(
        &w,
        &field(
            "s2",
            ", field_key, single, value_text",
            ", 'username', 1, 'b'",
            "text",
        ),
        "one single key per item",
        "UNIQUE constraint failed",
    );
    takes(
        &w,
        &field(
            "a1",
            ", field_key, claimed, value_text",
            ", 'alias', 1, 'Nick'",
            "text",
        ),
    );
    refuses(
        &w,
        &field(
            "a2",
            ", field_key, claimed, value_text",
            ", 'alias', 1, 'nick'",
            "text",
        ),
        "an alias has one holder",
        "UNIQUE constraint failed",
    );
    // A passkey is for a site and keeps key and generation together.
    let passkey = |id: &str, rp: &str, cols: &str, vals: &str| {
        format!(
            "INSERT INTO locker_item_passkey (id, item_id, rp_id, created_at, updated_at{cols})
             VALUES ('{id}', '{item}', '{rp}', '{AT}', '{AT}'{vals});"
        )
    };
    takes(
        &w,
        &passkey(
            "p1",
            "bank.example",
            ", private_key, key_id",
            &format!(", 'lk1:x', '{live}'"),
        ),
    );
    takes(&w, &passkey("p2", "bank.example", "", ""));
    refuses(
        &w,
        &passkey("p3", "  ", "", ""),
        "a passkey is for a site",
        "length(trim(rp_id)) > 0",
    );
    refuses(
        &w,
        &passkey("p4", "x.example", ", private_key", ", 'lk1:x'"),
        "a key names its generation",
        "(private_key IS NULL) = (key_id IS NULL)",
    );
    refuses(
        &w,
        &passkey("p5", "x.example", ", key_id", &format!(", '{live}'")),
        "a generation names its key",
        "(private_key IS NULL) = (key_id IS NULL)",
    );
    // The type is a lookup row; there is one key row.
    refuses(
        &w,
        &format!("UPDATE locker_item SET type = 'quantum_key' WHERE id = '{item}'"),
        "a type is a lookup row",
        "a built-in Locker field must match its type's storage kind and cardinality",
    );
    refuses(
        &w,
        &format!("INSERT INTO locker_key (key_id, created_at) VALUES ('second', '{AT}')"),
        "one key row",
        "id = 1",
    );
}

#[test]
fn every_locker_table_stamps_the_injected_clock() {
    let w = world("locker_clock");
    let item = item_id(&w);
    add(
        &w,
        &item,
        "login",
        "Bank",
        vec![plain("username", "me"), secret(&w, &item, "password", "x")],
    );
    let passkey = w.mint();
    w.ok(
        "locker.set_passkey",
        json!({ "item_id": item, "passkey_id": passkey, "rp_id": "bank.example",
                "private_key": common::locker::seal(&w, &passkey, "k"), "key_id": key_id(&w) }),
    );
    w.ok("locker.mark_used", json!({ "item_id": item }));
    w.ok("locker.mark_unlock_failed", json!({}));
    let day = w.vault().clock().now_text()[..10].to_owned();
    let iso =
        |column: &str| format!("strftime('%Y-%m-%dT%H:%M:%fZ', {column} / 1000.0, 'unixepoch')");
    let instants = w.strings(
        &format!("SELECT {created} FROM locker_key
         UNION ALL SELECT {created} || '|' || {updated} || '|' || ifnull({set}, '') FROM locker_item_field
         UNION ALL SELECT {created} || '|' || {updated} FROM locker_item_passkey
         UNION ALL SELECT {used} FROM locker_item",
        created = iso("created_at"),
        updated = iso("updated_at"),
        set = iso("value_set_at"),
        used = iso("last_used_at")),
        &[],
    );
    assert!(instants.len() >= 4);
    for row in instants {
        for stamp in row.split('|').filter(|stamp| !stamp.is_empty()) {
            assert!(
                stamp.starts_with(&day),
                "`{stamp}` is not the injected clock's ({day})"
            );
        }
    }
    let _ = id_of(&item, "x");
}
