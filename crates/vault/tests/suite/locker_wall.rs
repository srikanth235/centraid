//! LOCKER IS AN ORDINARY APP (#1214, K1, K2, K4, K6, K10): a Locker item is a link end, a
//! `[[title]]` target, taggable, holds attachments and is listed on a person's page like any
//! item; no Locker branch is in the links or the edges; the "hidden from every door that is not
//! Locker's" rule is gone. What stays different is sealing, and take-out: an item has no share,
//! "Export everything" leaves Locker out, and its contents leave only through Locker's own export,
//! which refuses on a phone with no passcode. (The unlock wall in front of opening Locker is a
//! screen's: the vault exposes the failed-unlock count and the stamps, proved in
//! `locker_commands.rs`.)

use crate::common;

use centraid_vault::links;
use centraid_vault::model::Kind;
use common::locker::{add, item_id, plain, secret, world};
use serde_json::json;

#[test]
fn an_item_is_linked_mentioned_tagged_attached_and_listed_on_a_persons_page_like_any_item() {
    let w = world("locker_ordinary");
    let item = item_id(&w);
    add(
        &w,
        &item,
        "login",
        "Acme Bank",
        vec![
            plain("username", "me"),
            secret(&w, &item, "password", "s3cret"),
        ],
    );
    let ada = w.person("Ada");
    let note = w.ok(
        "note.create",
        json!({ "title": "Money", "body": "Where I bank: [[Acme Bank]]" }),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    // A `[[title]]` resolves to the item, and the page of the item lists the note that says it.
    assert_eq!(
        w.one::<String>(
            "SELECT x.target_id FROM mention m LEFT JOIN mention_match x USING (token_id) WHERE m.token_index IS NOT NULL AND m.source_id = ?1",
            &[&note]
        ),
        item
    );
    let linked = |id: &str| w.vault().read(|c| links::linked(c, id)).unwrap();
    assert!(linked(&item).iter().any(|l| l.id == note && l.in_text));
    // A hand link, from either end.
    w.ok("link.add", json!({ "a": item, "b": ada }));
    assert!(linked(&item).iter().any(|l| l.id == ada));
    assert!(
        linked(&ada).iter().any(|l| l.id == item),
        "listed on the person's page"
    );
    w.ok("link.remove", json!({ "a": ada, "b": item }));
    assert!(!linked(&item).iter().any(|l| l.id == ada));
    // `with` a person and `about` anything, like a note or a task.
    w.ok(
        "edge.add",
        json!({ "from": item, "rel": "with", "to": ada }),
    );
    w.ok(
        "edge.add",
        json!({ "from": item, "rel": "about", "to": note }),
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM edge WHERE from_id = ?1 AND rel IN ('with', 'about')",
            &[&item]
        ),
        2
    );
    // Tagged, starred, archived and re-titled by the shared verbs.
    w.ok("tag.add", json!({ "id": item, "label": "banking" }));
    w.ok("flag.set", json!({ "id": item, "flag": "starred" }));
    w.ok(
        "entity.retitle",
        json!({ "id": item, "title": "Acme Savings" }),
    );
    assert_eq!(
        w.one::<i64>(
            "SELECT COUNT(*) FROM edge WHERE from_id = ?1 AND rel = 'tagged'",
            &[&item]
        ),
        1
    );
    // An attached document or photo is an ordinary item, never sealed.
    let scan = w.made(Kind::Document, "Statement scan");
    let photo = w.made(Kind::Photo, "Card photo");
    w.ok(
        "edge.add",
        json!({ "from": item, "rel": "attached", "to": scan }),
    );
    w.ok(
        "edge.add",
        json!({ "from": item, "rel": "attached", "to": photo }),
    );
    assert_eq!(
        w.strings(
            "SELECT e.kind FROM edge a JOIN entity e ON e.id = a.to_id
              WHERE a.from_id = ?1 AND a.rel = 'attached' ORDER BY e.kind",
            &[&item]
        ),
        ["document", "photo"]
    );
    // A page over `entity` or `edge` serves the item like any other (no Locker exclusion)...
    let page = |name: &str, from: &str, select: &[&str], sort: &str, pk: &str| {
        w.vault()
            .keyset_page(&centraid_vault::page::KeysetPage {
                name: name.to_owned(),
                select: select.iter().map(|c| (*c).to_owned()).collect(),
                from: from.to_owned(),
                predicate: None,
                binds: Vec::new(),
                sort_column: sort.to_owned(),
                pk_column: pk.to_owned(),
                descending: false,
                limit: 200,
                after: None,
                held_thumbnail: false,
                document_size: false,
            })
            .expect("served")
    };
    let entities = format!(
        "{:?}",
        page(
            "generic.entities",
            "entity",
            &["id", "kind", "title"],
            "id",
            "id"
        )
        .rows
    );
    assert!(entities.contains("Acme Savings"));
    let edges = format!(
        "{:?}",
        page(
            "generic.edges",
            "edge",
            &["from_id", "to_id"],
            "from_id",
            "to_id"
        )
        .rows
    );
    assert!(edges.contains(&item));
    // The actual Locker read door returns plain values and only a sealed marker for secrets.
    let fields = w
        .vault()
        .read(|connection| centraid_vault::commands::locker::reads::fields_of(connection, &item))
        .expect("Locker fields read");
    let username = fields
        .iter()
        .find(|field| field.field_key.as_deref() == Some("username"))
        .expect("username");
    assert_eq!(username.value.as_deref(), Some("me"));
    let password = fields
        .iter()
        .find(|field| field.field_key.as_deref() == Some("password"))
        .expect("password");
    assert!(password.sealed);
    assert!(password.value.is_none());
    assert!(!format!("{fields:?}").contains("s3cret"));
}

#[test]
fn an_items_contents_leave_only_through_lockers_own_export_which_needs_a_passcode() {
    let w = world("locker_takeout");
    let item = item_id(&w);
    let locker_title = "locker-only-title-7f06b8";
    let locker_plaintext = "locker-only-username-9d4a20";
    let locker_secret = "locker-only-secret-5c103e";
    add(
        &w,
        &item,
        "login",
        locker_title,
        vec![
            plain("username", locker_plaintext),
            secret(&w, &item, "password", locker_secret),
        ],
    );
    let passkey = w.mint();
    let sealed_passkey = common::locker::seal(&w, &passkey, "synthetic-passkey-key");
    w.ok(
        "locker.set_passkey",
        json!({ "item_id": item, "passkey_id": passkey, "rp_id": "wall.example",
                "private_key": sealed_passkey, "key_id": common::locker::key_id(&w) }),
    );
    // Confirmed, and refused on a phone with no passcode, in a sentence.
    let sentence = w.refused(
        "locker.export",
        json!({ "confirm": true, "device_passcode": false }),
    );
    assert!(sentence.contains("passcode"), "{sentence}");
    let out = w.ok(
        "locker.export",
        json!({ "confirm": true, "device_passcode": true }),
    );
    assert_eq!(out["item_count"], 1);
    let first = &out["items"][0]["fields"];
    assert!(
        first.to_string().contains("lk1:"),
        "a secret leaves as ciphertext for the core to open"
    );
    assert!(!out.to_string().contains(locker_secret));
    assert_eq!(out["items"][0]["passkeys"][0]["rp_id"], "wall.example");
    for hidden in ["private_key", sealed_passkey.as_str()] {
        assert!(
            !out.to_string().contains(hidden),
            "an export carries {hidden}"
        );
    }
    // It stamps no item: a file is not a use.
    assert!(
        w.one::<Option<String>>(
            "SELECT last_used_at FROM locker_item WHERE id = ?1",
            &[&item]
        )
        .is_none()
    );
    // The commands' own schema requires the confirmation.
    let unconfirmed = w.vault().execute(
        &w.registry,
        &centraid_vault::Principal::owner("phone"),
        &centraid_vault::Command::new(
            "locker.export",
            json!({ "confirm": false, "device_passcode": true }),
        ),
    );
    assert!(
        unconfirmed.is_err()
            || unconfirmed.unwrap().status != centraid_vault::CommandStatus::Executed
    );
    // The actual archive excludes Locker titles, fields and ciphertext. The independent
    // `vault_export` authorizer regression proves this export reads no Locker tables.
    let everything = w.ok("vault.export_all", json!({}));
    let archive =
        std::fs::read(everything["path"].as_str().expect("archive path")).expect("archive bytes");
    let entries = centraid_vault::portable::zip::stored_entries(&archive).expect("zip entries");
    let content = entries
        .iter()
        .flat_map(|(_, bytes)| bytes.iter().copied())
        .collect::<Vec<_>>();
    for private in [locker_title, locker_plaintext, locker_secret, "lk1:"] {
        assert!(
            !content
                .windows(private.len())
                .any(|part| part == private.as_bytes()),
            "the whole-vault archive included Locker data `{private}`"
        );
    }
}

#[test]
fn reprompt_match_mode_and_password_history_stay_behind_lockers_wall() {
    let w = world("locker_wall_stage1b");
    let item = item_id(&w);
    let pwd_id = common::locker::id_of(&item, "password");
    let live = common::locker::key_id(&w);
    let history_secret = "locker-wall-history-secret-8a3f";
    w.ok(
        "locker.add_item",
        json!({
            "item_id": item,
            "type": "login",
            "title": "WallStage1B",
            "reprompt": true,
            "fields": [
                plain("username", "walluser"),
                secret(&w, &item, "password", "locker-wall-current-secret"),
                { "field_key": "url", "value": "https://wall.example", "match_mode": "host" }
            ],
            "password_history": [
                {
                    "value": common::locker::seal(&w, &pwd_id, history_secret),
                    "key_id": live,
                    "last_used_at": "2024-03-01T00:00:00Z"
                }
            ]
        }),
    );

    let out = w.ok(
        "locker.export",
        json!({ "confirm": true, "device_passcode": true }),
    );
    assert_eq!(out["items"][0]["reprompt"], true);
    let url_field = out["items"][0]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["field_key"] == "url")
        .unwrap();
    assert_eq!(url_field["match_mode"], "host");

    let everything = w.ok("vault.export_all", json!({}));
    let archive =
        std::fs::read(everything["path"].as_str().expect("archive path")).expect("archive bytes");
    let entries = centraid_vault::portable::zip::stored_entries(&archive).expect("zip entries");
    let content = entries
        .iter()
        .flat_map(|(_, bytes)| bytes.iter().copied())
        .collect::<Vec<_>>();
    for private in ["WallStage1B", "walluser", history_secret, "lk1:"] {
        assert!(
            !content
                .windows(private.len())
                .any(|part| part == private.as_bytes()),
            "the whole-vault archive included Locker data `{private}`"
        );
    }
}
