//! A conversation in the v0 tables (#1214): a chat is an ordinary trashable entity (L5); a turn is
//! saved in one commit with its cards and attachments; a reason and a notice are lookup rows (A1);
//! a proposal settles once; the assistant's changes are the assistant's in history (B4); a card and
//! an attachment hold no word of the item they show, so a purge leaves none of its words in a chat,
//! and a thumbnail is released with its chat. The rules the database holds for these tables are also
//! written as raw SQL in `schema_rules.rs`.

use crate::common;

use centraid_vault::commands::Registry;
use centraid_vault::model::Kind;
use centraid_vault::{Command, CommandStatus, Principal};
use common::world::{AT, World};
use serde_json::{Value, json};

const PIXEL_A: &str = "data:image/jpeg;base64,/9j/4AAQSkZJRgABAQ==";
const PIXEL_B: &str = "data:image/jpeg;base64,/9j/4AAQSkZJRgABAQEB";

fn world(seed: &str) -> World {
    World {
        scratch: common::Scratch::founded_with_blobs(seed).expect("a vault"),
        registry: Registry::with_system_commands().expect("a registry"),
    }
}

fn answered(text: &str) -> Value {
    json!({ "outcome": "answered", "text": text })
}

fn card(id: &str) -> Value {
    json!({ "entity_id": id, "qualifier": "due" })
}

fn turn_input(thread: Option<&str>, question: &str, answer: Value) -> Value {
    let mut input = json!({ "turn": { "question": { "text": question }, "answer": answer } });
    if let Some(thread) = thread {
        input["thread_id"] = json!(thread);
    }
    input
}

fn turn(w: &World, thread: Option<&str>, question: &str, answer: Value) -> Value {
    w.ok("thread.save_turn", turn_input(thread, question, answer))
}

fn chat(w: &World, question: &str) -> String {
    turn(w, None, question, answered("ok"))["thread_id"]
        .as_str()
        .expect("a thread")
        .to_owned()
}

/// Whether a word finds the chat in the search index.
fn finds(w: &World, word: &str, thread: &str) -> bool {
    w.one::<i64>("WITH hits AS (SELECT CASE WHEN s.rowid<0 THEN p.entity_n ELSE s.rowid END n FROM search s LEFT JOIN search_part p ON p.rowid=-s.rowid WHERE search MATCH ?1) SELECT count(DISTINCT e.id) FROM hits h JOIN search_entry s ON s.rowid=h.n JOIN entity e ON e.n=s.rowid OR EXISTS(SELECT 1 FROM edge l WHERE l.from_id=s.id AND l.to_id=e.id AND l.rel IN ('about','with')) WHERE e.id=?2", &[&format!("\"{word}\""), thread]) > 0
}

fn count(w: &World, sql: &str, params: &[&str]) -> i64 {
    w.one(sql, params)
}

fn listed(w: &World) -> Vec<String> {
    w.vault()
        .chat_threads(50)
        .expect("a list")
        .into_iter()
        .map(|row| row.thread_id)
        .collect()
}

fn on_disk(w: &World, hash: &str) -> bool {
    w.vault().blobs().expect("a store").has(hash).expect("asks")
}

fn hashes(value: &Value) -> Vec<String> {
    value
        .as_array()
        .expect("`released` is a list of hashes")
        .iter()
        .map(|hash| hash.as_str().expect("a hash").to_owned())
        .collect()
}

fn plan(w: &World, sql: &str) -> String {
    w.vault()
        .read(|c| {
            let mut statement = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
            let rows = statement
                .query_map([], |row| row.get::<_, String>(3))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows.join(" | "))
        })
        .expect("a plan")
}

// ---------------------------------------------------------------------------------------------
// 1. Threads: create, rename, trash, restore, Delete forever; newest first
// ---------------------------------------------------------------------------------------------

#[test]
fn a_turn_is_one_commit_with_its_cards_and_attachments() {
    let w = world("chat_turn");
    let task = w.bare(Kind::Task, "Pay the rent", None);
    let saved = w.ok(
        "thread.save_turn",
        json!({
          "scope_app": "calendar",
          "turn": {
            "question": { "text": "what   is due\ntoday?", "attachments": [
              { "form": "image", "label": "receipt", "thumbnail_data_uri": PIXEL_A }] },
            "answer": { "outcome": "answered", "text": "Rent.", "cards": [card(&task)] }
          }
        }),
    );
    let thread = saved["thread_id"].as_str().unwrap();
    assert_eq!(saved["title"], "what is due today?");
    assert_eq!(
        (
            saved["user_ordinal"].as_i64(),
            saved["assistant_ordinal"].as_i64()
        ),
        (Some(0), Some(1))
    );
    // The chat is an entity of its own kind, with its scope on its kind row, and no home.
    assert_eq!(
        count(
            &w,
            "SELECT count(*) FROM entity WHERE id = ?1 AND kind = 'thread' AND parent_id IS NULL",
            &[thread]
        ),
        1
    );
    assert_eq!(
        w.one::<String>("SELECT scope FROM thread WHERE id = ?1", &[thread]),
        "calendar"
    );
    // The thumbnail is rented from the blob plane; the card is a row naming the item and no word.
    assert_eq!(
        count(
            &w,
            "SELECT count(*) FROM message_part WHERE part = 'attachment' AND thread_id = ?1 AND thumb IS NOT NULL",
            &[thread]
        ),
        1
    );
    assert_eq!(
        w.strings(
            &format!("SELECT ordinal || ':' || CAST(position AS INTEGER) || ':' || {} || ':' || qualifier
               FROM message_part WHERE part = 'card' AND thread_id = ?1", common::uuid_sql("entity_id")),
            &[thread]
        ),
        [format!("1:0:{task}:due")]
    );
    // The reader gives it back whole, with the title read now.
    let stored = w.vault().chat_thread(thread).unwrap().expect("a thread");
    assert_eq!(stored.messages.len(), 2);
    let shown = &stored.messages[1].cards[0];
    assert_eq!(
        (
            shown.kind.as_str(),
            shown.row_id.as_str(),
            shown.qualifier.as_str()
        ),
        ("task", task.as_str(), "due")
    );
    assert_eq!(shown.title, "Pay the rent");
    w.ok(
        "entity.retitle",
        json!({ "id": task, "title": "Pay the landlord" }),
    );
    let stored = w.vault().chat_thread(thread).unwrap().expect("a thread");
    assert_eq!(stored.messages[1].cards[0].title, "Pay the landlord");
    assert_eq!(stored.messages[0].attachments[0].form, "image");
    assert_eq!(stored.messages[0].attachments[0].label, "receipt");
    assert!(stored.messages[0].attachments[0].thumbnail_path.is_some());
    assert_eq!(stored.thread.scope_app.as_deref(), Some("calendar"));
}

#[test]
fn threads_list_newest_activity_first_and_the_list_walks_an_index() {
    let w = world("chat_order");
    let a = chat(&w, "alpha");
    let b = chat(&w, "beta");
    assert_eq!(listed(&w), [b.clone(), a.clone()]);
    turn(&w, Some(&a), "more", answered("m"));
    assert_eq!(listed(&w), [a, b]);
    // The list reads live chats from the (kind, live, newest) index and sorts nothing.
    let sql = centraid_vault::chat::THREAD_LIST_SQL.replace("?1", "10");
    let plan = plan(&w, &sql);
    assert!(plan.contains("entity_by_updated"), "{plan}");
    assert!(!plan.contains("TEMP B-TREE"), "{plan}");
    assert!(!plan.contains("SCAN"), "{plan}");
}

#[test]
fn a_chat_is_renamed_trashed_restored_and_deleted_forever_like_every_kind() {
    let w = world("chat_trash");
    let keep = chat(&w, "keep this");
    let thread = turn(&w, None, "invoices from the plumber", answered("zanzibar"))["thread_id"]
        .as_str()
        .unwrap()
        .to_owned();
    // Renamed by the one verb: no door of its own, and never to nothing.
    w.ok(
        "entity.retitle",
        json!({ "id": thread, "title": "  Home repairs " }),
    );
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&thread]),
        "Home repairs"
    );
    assert!(
        w.refused("entity.retitle", json!({ "id": thread, "title": "  " }))
            .contains("Enter a name for the chat.")
    );
    assert!(finds(&w, "repairs", &thread));
    assert_eq!(listed(&w).len(), 2);

    // Trashed: out of every list, out of search, out of the reader, and nothing is saved into it.
    w.ok("entity.trash", json!({ "id": thread }));
    assert_eq!(
        count(
            &w,
            "SELECT count(*) FROM entity WHERE id = ?1 AND deleted_at IS NOT NULL AND purge_at IS NOT NULL",
            &[&thread]
        ),
        1,
        "the trash stamps a chat like every kind"
    );
    assert_eq!(listed(&w), std::slice::from_ref(&keep));
    assert!(w.vault().chat_thread(&thread).unwrap().is_none());
    assert!(
        w.vault()
            .chat_thread_rows(&[thread.clone(), keep.clone()])
            .unwrap()
            .iter()
            .all(|row| row.thread_id == keep)
    );
    assert!(
        !finds(&w, "repairs", &thread),
        "a trashed chat is not found by its title"
    );
    assert!(!finds(&w, "plumber", &thread), "nor by what was asked");
    assert!(
        w.refused(
            "thread.save_turn",
            turn_input(Some(&thread), "more", answered("a"))
        )
        .contains("Restore this chat from Trash first.")
    );
    assert!(
        w.refused(
            "thread.settle_proposal",
            json!({ "thread_id": thread, "outcome": "applied" })
        )
        .contains("Restore this chat from Trash first.")
    );

    // Restored: back in the list and in search, as it was.
    w.ok("entity.restore", json!({ "id": thread }));
    assert_eq!(listed(&w).len(), 2);
    assert!(finds(&w, "repairs", &thread) && finds(&w, "plumber", &thread));
    assert_eq!(
        w.vault()
            .chat_thread(&thread)
            .unwrap()
            .unwrap()
            .messages
            .len(),
        2
    );

    // Delete forever is the shared purge: a live chat goes to the trash first, then it is gone
    // with every message, attachment and word.
    assert!(
        w.refused("entity.purge", json!({ "id": thread }))
            .contains("Move “Home repairs” to Trash first.")
    );
    w.ok("entity.trash", json!({ "id": thread }));
    w.ok("entity.purge", json!({ "id": thread }));
    for (table, column) in [
        ("entity", "id"),
        ("thread", "id"),
        ("message", "thread_id"),
        ("message_part", "thread_id"),
    ] {
        assert_eq!(
            count(
                &w,
                &format!("SELECT count(*) FROM {table} WHERE {column} = ?1"),
                &[&thread]
            ),
            0,
            "{table}"
        );
    }
    assert!(!finds(&w, "plumber", &thread));
    assert_eq!(listed(&w), [keep]);
}

#[test]
fn emptying_the_chat_trash_erases_only_chats_and_the_thirty_days_erase_covers_them() {
    let w = world("chat_empty_trash");
    let kept = chat(&w, "still here");
    let gone = chat(&w, "old words");
    let due = chat(&w, "overdue words");
    let task = w.ok("task.add", json!({ "title": "Renew" }))["id"]
        .as_str()
        .expect("a task")
        .to_owned();
    w.ok("entity.trash", json!({ "ids": [gone, task] }));
    let messages = "SELECT count(*) FROM message WHERE thread_id = ?1";

    w.ok("entity.empty_trash", json!({ "kinds": ["thread"] }));
    assert_eq!(count(&w, messages, &[&gone]), 0);
    assert_eq!(count(&w, messages, &[&kept]), 2);
    assert_eq!(
        count(&w, "SELECT count(*) FROM entity WHERE id = ?1", &[&task]),
        1
    );

    w.ok("entity.trash", json!({ "id": due }));
    assert_eq!(
        w.one::<i64>(
            "SELECT (purge_at - deleted_at) / 86400000 FROM entity WHERE id = ?1",
            &[&due]
        ),
        30
    );
    w.vault()
        .empty_overdue_trash(&w.registry, 50)
        .expect("a pass");
    assert_eq!(count(&w, messages, &[&due]), 2);
    w.scratch.clock.advance_ms(30 * 86_400_000);
    chat(&w, "a month on");
    w.scratch.clock.advance_ms(86_400_000);
    w.vault()
        .empty_overdue_trash(&w.registry, 50)
        .expect("a pass");
    assert_eq!(count(&w, messages, &[&due]), 0);
}

#[test]
fn a_chat_is_titled_by_words_and_the_kind_says_it_needs_one() {
    let w = world("chat_title");
    assert_eq!(
        w.one::<i64>(
            "SELECT may_be_unnamed FROM entity_kind WHERE code = 'thread'",
            &[]
        ),
        0
    );
    assert!(
        w.refused("thread.save_turn", turn_input(None, "  \n ", answered("a")))
            .contains("titled by a question with words")
    );
    assert_eq!(
        count(&w, "SELECT count(*) FROM entity WHERE kind = 'thread'", &[]),
        0
    );
}

// ---------------------------------------------------------------------------------------------
// A chat is not a link end, not a `[[title]]` target and takes no tag
// ---------------------------------------------------------------------------------------------

#[test]
fn a_chat_is_no_link_end_no_title_target_and_takes_no_tag() {
    let w = world("chat_linkable");
    let thread = chat(&w, "Weekend plans");
    assert_eq!(
        w.one::<i64>(
            "SELECT linkable FROM entity_kind WHERE code = 'thread'",
            &[]
        ),
        0
    );
    let note = w.ok(
        "note.create",
        json!({ "title": "N", "body": "see [[Weekend plans]]" }),
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        w.one::<i64>(
            "SELECT count(*) FROM mention m JOIN mention_match x USING (token_id) WHERE m.source_id = ?1 AND m.token_index IS NOT NULL",
            &[&note]
        ),
        0,
        "a chat's title is no `[[title]]` target"
    );
    assert_eq!(
        w.refused("tag.add", json!({ "id": thread, "label": "x" })),
        "a thread does not take a tag"
    );
    // A hand-made link names a chat at neither end.
    let thread_noun = Kind::Thread.noun();
    for (a, b) in [(&note, &thread), (&thread, &note)] {
        let sentence = w.refused("link.add", json!({ "a": a, "b": b }));
        assert!(
            sentence.contains("cannot be linked") && sentence.contains(thread_noun.as_str()),
            "expected the linkable-kind guard to refuse a thread, got: {sentence}"
        );
    }
    assert_eq!(count(&w, "SELECT count(*) FROM edge", &[]), 0);
}

// ---------------------------------------------------------------------------------------------
// 2. Messages: order, outcomes, seeded reasons and notices
// ---------------------------------------------------------------------------------------------

#[test]
fn messages_are_appended_in_order_and_each_outcome_is_kept() {
    let w = world("chat_messages");
    let thread = chat(&w, "first");
    turn(
        &w,
        Some(&thread),
        "second",
        json!({ "outcome": "stopped", "text": "par" }),
    );
    turn(
        &w,
        Some(&thread),
        "third",
        json!({ "outcome": "refused", "refusal": "no_tool_fits", "text": "" }),
    );
    turn(
        &w,
        Some(&thread),
        "fourth",
        json!({ "outcome": "proposed", "text": "Mark it done?" }),
    );
    let rows =
        w.vault()
            .read(|c| {
                Ok(c.prepare(
                "SELECT ordinal, role, outcome FROM message WHERE thread_id = ?1 ORDER BY ordinal",
            )?
            .query_map([common::bind_param(&thread)], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?)
            })
            .unwrap();
    let outcomes: Vec<&str> = rows
        .iter()
        .map(|(_, _, outcome)| outcome.as_str())
        .collect();
    assert_eq!(
        outcomes,
        [
            "sent", "answered", "sent", "stopped", "sent", "refused", "sent", "proposed"
        ]
    );
    assert!(rows.iter().enumerate().all(|(i, (ordinal, role, _))| {
        *ordinal == i64::try_from(i).unwrap()
            && role == if i % 2 == 0 { "user" } else { "assistant" }
    }));
    // The reader gives them in the same order.
    let stored = w.vault().chat_thread(&thread).unwrap().unwrap();
    assert_eq!(
        stored
            .messages
            .iter()
            .map(|m| m.ordinal)
            .collect::<Vec<_>>(),
        (0..8).collect::<Vec<_>>()
    );
    assert_eq!(stored.messages[5].refusal.as_deref(), Some("no_tool_fits"));
}

#[test]
fn a_refusal_names_a_seeded_reason_and_a_notice_a_seeded_notice() {
    let w = world("chat_lookups");
    let reasons = w.strings(
        "SELECT code FROM vocab WHERE domain = 'message_refusal' ORDER BY code",
        &[],
    );
    assert_eq!(reasons.len(), 9, "{reasons:?}");
    for reason in &reasons {
        turn(
            &w,
            None,
            "q",
            json!({ "outcome": "refused", "refusal": reason }),
        );
    }
    assert_eq!(
        count(
            &w,
            "SELECT count(DISTINCT refusal) FROM message WHERE outcome = 'refused'",
            &[]
        ),
        9
    );
    // A reason no row of the lookup names is refused in a sentence that does not quote it, and so
    // is a refused turn with no reason and a reason on a turn that was not refused.
    let sentence = w.refused(
        "thread.save_turn",
        turn_input(
            None,
            "q",
            json!({ "outcome": "refused", "refusal": "zebra_secret" }),
        ),
    );
    assert!(sentence.contains("isn’t a `reason`"), "{sentence}");
    assert!(!sentence.contains("zebra_secret"), "{sentence}");
    assert!(
        w.refused(
            "thread.save_turn",
            turn_input(None, "q", json!({ "outcome": "refused" }))
        )
        .contains("names its reason")
    );
    assert!(
        w.refused(
            "thread.save_turn",
            turn_input(
                None,
                "q",
                json!({ "outcome": "answered", "refusal": "no_tool_fits" })
            )
        )
        .contains("names its reason")
    );
    // A notice likewise.
    let notice = w.strings(
        "SELECT code FROM vocab WHERE domain = 'message_notice'",
        &[],
    );
    assert_eq!(notice, ["doc_truncated"]);
    let thread = turn(
        &w,
        None,
        "q",
        json!({ "outcome": "answered", "text": "a", "notice": "doc_truncated" }),
    )["thread_id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        w.vault().chat_thread(&thread).unwrap().unwrap().messages[1]
            .notice
            .as_deref(),
        Some("doc_truncated")
    );
    let sentence = w.refused(
        "thread.save_turn",
        turn_input(
            None,
            "q",
            json!({ "outcome": "answered", "notice": "zebra_secret" }),
        ),
    );
    assert!(sentence.contains("isn’t a `notice`"), "{sentence}");
    assert!(!sentence.contains("zebra_secret"), "{sentence}");
    // The reasons are rows a migration writes: nothing else adds one, so the command's list is the
    // table's and never a copy of it.
    assert!(
        w.vault()
            .commit(|tx| {
                tx.connection().execute(
                    "INSERT INTO vocab (domain, code) VALUES ('message_refusal', 'brand_new')",
                    [],
                )?;
                Ok(())
            })
            .is_err()
    );
}

#[test]
fn a_refusal_never_quotes_what_was_said() {
    let w = world("chat_sealed");
    let thread = chat(&w, "my secret question");
    // A settled line past its bound fails the schema, whose message quotes the value that failed.
    let long = format!("a secret name {}", "x".repeat(20_100));
    let sentence = w.refused(
        "thread.settle_proposal",
        json!({ "thread_id": thread, "outcome": "applied", "text": long }),
    );
    assert!(!sentence.contains("secret name"), "{sentence}");
    assert!(sentence.contains("‹sealed›"), "{sentence}");
    assert_eq!(count(&w, "SELECT count(*) FROM action_key", &[]), 0);
}

fn revise(w: &World, thread: &str, question: &str, answer: Value) -> Value {
    let mut input = turn_input(Some(thread), question, answer);
    input["revise_last"] = json!(true);
    w.ok("thread.save_turn", input)
}

#[test]
fn asking_the_last_question_again_keeps_the_old_exchange_as_an_earlier_version() {
    let w = world("chat_revise");
    let thread = chat(&w, "first");
    turn(&w, Some(&thread), "second", answered("two"));
    let saved = revise(&w, &thread, "replacement", answered("two, again"));
    assert_eq!(saved["revises"], 2);
    assert_eq!(saved["assistant_ordinal"], 5);
    let more = revise(&w, &thread, "third try", answered("two, thrice"));
    assert_eq!(more["revises"], 2, "a group is named by its first question");
    assert_eq!(
        count(
            &w,
            "SELECT count(*) FROM message WHERE thread_id = ?1",
            &[&thread]
        ),
        8
    );
    assert_eq!(
        count(
            &w,
            "SELECT count(*) FROM message WHERE thread_id = ?1 AND role = 'user' AND version_group = 2",
            &[&thread]
        ),
        3
    );
    for word in ["second", "replacement", "third"] {
        assert!(
            finds(&w, word, &thread),
            "search finds the version that said {word}"
        );
    }
    assert_eq!(
        w.vault().recent_chat_exchanges(&thread, false).unwrap(),
        vec![
            ("first".to_owned(), "ok".to_owned()),
            ("third try".to_owned(), "two, thrice".to_owned())
        ],
        "the model sees the newest version only"
    );
    assert_eq!(
        w.vault().recent_chat_exchanges(&thread, true).unwrap(),
        vec![("first".to_owned(), "ok".to_owned())],
        "a retry sees what came before the whole group"
    );
    assert!(
        w.refused(
            "thread.save_turn",
            json!({ "revise_last": true,
            "turn": { "question": { "text": "q" }, "answer": answered("a") } })
        )
        .contains("no earlier question")
    );
    w.ok("entity.trash", json!({"id": thread}));
    w.ok("entity.purge", json!({"id": thread}));
    assert_eq!(count(&w, "SELECT count(*) FROM message", &[]), 0);
}

#[test]
fn an_applied_answer_cannot_be_asked_again_and_a_waiting_proposal_is_dismissed_with_it() {
    let w = world("chat_revise_outcomes");
    let thread = turn(
        &w,
        None,
        "Set reminder",
        json!({"outcome":"proposed","text":"Set?"}),
    )["thread_id"]
        .as_str()
        .unwrap()
        .to_owned();
    revise(&w, &thread, "Set another", answered("Said no"));
    assert_eq!(
        count(
            &w,
            "SELECT count(*) FROM message WHERE thread_id = ?1 AND outcome = 'dismissed'",
            &[&thread]
        ),
        1,
        "the superseded proposal was dismissed in the same commit"
    );
    assert_eq!(
        count(
            &w,
            "SELECT count(*) FROM message WHERE thread_id = ?1 AND outcome = 'proposed'",
            &[&thread]
        ),
        0
    );
    let again = revise(
        &w,
        &thread,
        "Set again",
        json!({"outcome":"proposed","text":"Set?"}),
    );
    assert_eq!(again["revises"], 0);
    w.ok(
        "thread.settle_proposal",
        json!({"thread_id":thread,"outcome":"applied","text":"Set"}),
    );
    let mut input = turn_input(Some(&thread), "Set once more", answered("x"));
    input["revise_last"] = json!(true);
    assert!(
        w.refused("thread.save_turn", input)
            .contains("already made a change")
    );
}

#[test]
fn the_apps_an_answer_read_are_saved_with_it_in_order() {
    let w = world("chat_apps");
    let saved = turn(
        &w,
        None,
        "Who is at lunch?",
        json!({"outcome":"answered","text":"Ana","apps":["calendar","people"]}),
    );
    let thread = saved["thread_id"].as_str().unwrap();
    assert_eq!(
        w.one::<String>(
            "SELECT group_concat(qualifier, ',') FROM message_part WHERE thread_id = ?1 AND part = 'app' AND ordinal = 1",
            &[thread]
        ),
        "calendar,people"
    );
    assert!(
        w.run(
            "thread.save_turn",
            json!({"turn":{"question":{"text":"q"},"answer":{"outcome":"answered","text":"a","apps":["nowhere"]}}}),
        )
        .status
            != CommandStatus::Executed
    );
}

#[test]
fn the_roster_is_the_schemas_not_a_check() {
    let w = world("chat_roster");
    let attempt = |scope: Value| {
        let mut input = json!({ "turn": { "question": { "text": "q" },
            "answer": { "outcome": "answered", "text": "a" } } });
        input["scope_app"] = scope;
        w.run("thread.save_turn", input).status
    };
    assert_eq!(attempt(json!(null)), CommandStatus::Executed);
    for app in ["health", "locker", "photos", "reminders"] {
        assert_eq!(attempt(json!(app)), CommandStatus::Executed, "{app}");
    }
    // There is no `tasks` app: the tasks are Reminders'.
    for app in ["tasks", "weather"] {
        assert_ne!(attempt(json!(app)), CommandStatus::Executed, "{app}");
    }
}

/// ONE APP IS ONE WORD (#1128, principle 6 of the model): no app word is in the vault's DDL. A
/// thread's `scope` is a bare column the `thread.save_turn` command holds to the roster, never a
/// CHECK.
#[test]
fn the_ddl_holds_no_app_word_and_a_threads_scope_is_a_bare_column() {
    let ddl_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../contracts/schema/vault-ddl.sql");
    let ddl = std::fs::read_to_string(ddl_path).expect("the vault DDL");
    let thread = ddl
        .split("CREATE TABLE thread (")
        .nth(1)
        .and_then(|rest| rest.split(") STRICT;").next())
        .expect("the thread table");
    let scope = thread
        .lines()
        .find(|line| line.trim_start().starts_with("scope "))
        .expect("the scope column");
    let scope = scope.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        scope.contains("scope TEXT,") && !scope.contains("CHECK"),
        "{scope}"
    );
    // `health` is also the word of a phone store a followed origin names; `calendar` of a
    // container kind and of a phone store. Neither is the app there.
    let outside_stores: String = ddl
        .lines()
        .filter(|line| {
            !line.contains("system IN (")
                && !line.contains("'area','calendar'")
                && !line.contains("AS ('calendar')")
                && !line.starts_with("INSERT INTO")
                && !line.trim_start().starts_with("('")
                && !line.trim_start().starts_with("--")
        })
        .collect::<Vec<_>>()
        .join("\n");
    for app in centraid_vault::roster::APPS {
        assert!(
            !outside_stores.contains(&format!("'{}'", app.id)),
            "{}",
            app.id
        );
    }
}

// ---------------------------------------------------------------------------------------------
// 3. Proposals
// ---------------------------------------------------------------------------------------------

#[test]
fn a_proposal_settles_once_as_each_of_its_four_outcomes() {
    let w = world("chat_settle");
    let proposed = json!({ "outcome": "proposed", "text": "Mark it done?" });
    for outcome in ["applied", "dismissed", "stale", "failed"] {
        let saved = turn(&w, None, "finish the rent", proposed.clone());
        let thread = saved["thread_id"].as_str().unwrap();
        assert!(w.vault().chat_proposal_waiting(thread).unwrap());
        let settled = w.ok(
            "thread.settle_proposal",
            json!({ "thread_id": thread, "outcome": outcome, "text": "The line it was told." }),
        );
        assert_eq!(settled["settled"], true, "{outcome}");
        assert!(!w.vault().chat_proposal_waiting(thread).unwrap());
        let last = w
            .vault()
            .chat_thread(thread)
            .unwrap()
            .unwrap()
            .messages
            .pop()
            .unwrap();
        assert_eq!(
            (last.outcome.as_str(), last.text.as_str()),
            (outcome, "The line it was told.")
        );
        // A tap delivered twice settles once.
        assert_eq!(
            w.ok(
                "thread.settle_proposal",
                json!({ "thread_id": thread, "outcome": outcome })
            )["settled"],
            false
        );
        // A settled proposal does not settle another way.
        let other = if outcome == "applied" {
            "failed"
        } else {
            "applied"
        };
        assert!(
            w.refused(
                "thread.settle_proposal",
                json!({ "thread_id": thread, "outcome": other })
            )
            .contains("Nothing is waiting")
        );
    }
}

#[test]
fn a_new_turn_dismisses_the_proposal_waiting_and_only_the_last_can_wait() {
    let w = world("chat_dismiss");
    let proposed = json!({ "outcome": "proposed", "text": "Mark it done?" });
    let thread = turn(&w, None, "finish the rent", proposed.clone())["thread_id"]
        .as_str()
        .unwrap()
        .to_owned();
    turn(&w, Some(&thread), "again", proposed);
    turn(&w, Some(&thread), "never mind", answered("ok"));
    assert_eq!(
        count(
            &w,
            "SELECT count(*) FROM message WHERE thread_id = ?1 AND outcome = 'dismissed'",
            &[&thread]
        ),
        2
    );
    assert_eq!(
        count(
            &w,
            "SELECT count(*) FROM message WHERE thread_id = ?1 AND outcome = 'proposed'",
            &[&thread]
        ),
        0
    );
    // The database holds the lifecycle even against a writer that bypasses the command.
    let bypass = w.vault().commit(|tx| {
        tx.connection().execute(
            "UPDATE message SET outcome = 'proposed' WHERE thread_id = ?1 AND outcome = 'dismissed'",
            [common::bind_param(&thread)],
        )?;
        Ok(())
    });
    assert!(bypass.is_err());
}

#[test]
fn a_card_is_an_item_and_a_closed_code_and_no_word_of_it() {
    let w = world("chat_card_rows");
    let note = w.bare(Kind::Note, "Quarterly zanzibar plan", None);
    let thread = chat(&w, "q");
    let saved = turn(
        &w,
        Some(&thread),
        "q",
        json!({ "outcome": "answered", "text": "a", "cards": [
            { "entity_id": note }, { "entity_id": note, "qualifier": "edit_secret" }] }),
    );
    let assistant = saved["assistant_ordinal"].as_i64().unwrap().to_string();
    assert_eq!(
        w.strings(
            "SELECT CAST(position AS INTEGER) || ':' || ifnull(qualifier, '-') FROM message_part
              WHERE part = 'card' AND thread_id = ?1 AND ordinal = ?2 ORDER BY position",
            &[&thread, &assistant]
        ),
        ["0:-", "1:edit_secret"]
    );
    // A card carries no title, subtitle, meta, app or entity word, and a code is a short closed word.
    for bad in [
        json!({ "entity_id": note, "title": "x" }),
        json!({ "entity_id": note, "app": "notes" }),
        json!({ "entity_id": note, "qualifier": "reveal:password" }),
        json!({ "entity_id": note, "qualifier": "Due" }),
        json!({ "entity_id": note, "qualifier": "a_code_that_is_much_too_long_to_be_one" }),
        json!({ "title": "x" }),
    ] {
        assert_ne!(
            w.run(
                "thread.save_turn",
                turn_input(
                    Some(&thread),
                    "q",
                    json!({ "outcome": "answered", "cards": [bad.clone()] })
                )
            )
            .status,
            CommandStatus::Executed,
            "{bad}"
        );
    }
    // An item that is not there is saved as a card with no item: a tombstone from the start.
    let said = turn(
        &w,
        Some(&thread),
        "q",
        json!({ "outcome": "answered", "text": "a", "cards": [card("not-an-item")] }),
    );
    assert_eq!(
        w.one::<Option<String>>(
            "SELECT entity_id FROM message_part WHERE part = 'card' AND thread_id = ?1 AND ordinal = ?2",
            &[
                &thread,
                &said["assistant_ordinal"].as_i64().unwrap().to_string()
            ]
        ),
        None
    );
}

#[test]
fn a_purged_item_leaves_none_of_its_words_in_a_chat_and_its_card_is_a_tombstone() {
    let w = world("chat_purge_words");
    let note = w.bare(Kind::Note, "Quarterly zanzibar plan", None);
    let photo = w.bare(Kind::Photo, "Zanzibar sunset", None);
    let doc = document(&w, "Zanzibar itinerary", "text/plain", "some words");
    let saved = w.ok(
        "thread.save_turn",
        json!({ "turn": { "question": { "text": "what is in these", "attachments": [
            { "form": "photo", "entity_id": photo },
            { "form": "document", "entity_id": doc }] },
            "answer": { "outcome": "answered", "text": "It is a sunset.", "cards": [card(&note)] } } }),
    );
    let thread = saved["thread_id"].as_str().unwrap().to_owned();
    w.ok(
        "thread.save_turn",
        json!({ "thread_id": thread, "turn": { "question": { "text": "which note?" },
            "answer": { "outcome": "answered", "text": "Quarterly zanzibar plan is a note.",
                "reply": { "kind": "list" }, "cards": [card(&note)] } } }),
    );
    w.ok(
        "thread.save_turn",
        json!({ "thread_id": thread, "turn": { "question": { "text": "and this?", "attachments": [
            { "form": "image", "label": "receipt", "thumbnail_data_uri": PIXEL_A }] },
            "answer": answered("A receipt.") } }),
    );
    let stored = w.vault().chat_thread(&thread).unwrap().unwrap();
    assert_eq!(stored.messages[1].cards[0].title, "Quarterly zanzibar plan");
    assert_eq!(
        stored
            .messages
            .iter()
            .flat_map(|m| &m.attachments)
            .map(|a| a.label.as_str())
            .collect::<Vec<_>>(),
        ["Zanzibar sunset", "Zanzibar itinerary", "receipt"]
    );
    for id in [&note, &photo, &doc] {
        w.ok("entity.trash", json!({ "id": id }));
        w.ok("entity.purge", json!({ "id": id }));
    }
    // No text column of the chat holds a word of what was purged.
    for (table, column) in [
        ("message", "text"),
        ("message", "reply"),
        ("message_part", "qualifier"),
        ("message_part", "label"),
    ] {
        for held in w.strings(
            &format!("SELECT ifnull({column}, '') FROM {table} WHERE thread_id = ?1"),
            &[&thread],
        ) {
            let held = held.to_lowercase();
            assert!(
                !held.contains("zanzibar") && !held.contains("quarterly"),
                "{table}.{column}: {held}"
            );
        }
    }
    let stored = w.vault().chat_thread(&thread).unwrap().unwrap();
    let card = &stored.messages[1].cards[0];
    assert_eq!(card.title, centraid_vault::chat::DELETED_ITEM);
    assert_eq!((card.kind.as_str(), card.row_id.as_str()), ("", ""));
    let labels: Vec<&str> = stored
        .messages
        .iter()
        .flat_map(|m| &m.attachments)
        .map(|a| a.label.as_str())
        .collect();
    assert_eq!(
        labels,
        [
            centraid_vault::chat::DELETED_PHOTO,
            centraid_vault::chat::DELETED_DOCUMENT,
            "receipt"
        ],
        "an image keeps its own label"
    );
}

#[test]
fn a_thread_reopens_with_the_live_title_of_an_attached_photo_or_a_tombstone() {
    let w = world("chat_history");
    let photo = w.bare(Kind::Photo, "Truckee river bend", None);
    let doc = document(&w, "Tahoe packing list", "text/plain", "tent");
    let thread = w.ok(
        "thread.save_turn",
        json!({ "turn": { "question": { "text": "what is this?", "attachments": [
            { "form": "photo", "entity_id": photo },
            { "form": "document", "entity_id": doc }] },
            "answer": answered("A river.") } }),
    )["thread_id"]
        .as_str()
        .unwrap()
        .to_owned();
    turn(&w, Some(&thread), "no attachment", answered("plain"));
    turn(&w, Some(&thread), "an image", answered("A receipt."));
    w.ok(
        "thread.save_turn",
        json!({ "thread_id": thread, "turn": { "question": { "text": "and this?", "attachments": [
            { "form": "image", "label": "receipt", "thumbnail_data_uri": PIXEL_A }] },
            "answer": { "outcome": "refused", "refusal": "model_failed" } } }),
    );
    let history = w.vault().chat_thread(&thread).unwrap().unwrap().messages;
    assert_eq!(history[0].text, "what is this?");
    assert_eq!(history[1].text, "A river.");
    assert_eq!(history[0].attachments[0].label, "Truckee river bend");
    assert_eq!(history[0].attachments[1].label, "Tahoe packing list");
    let recent = w.vault().recent_chat_exchanges(&thread, false).unwrap();
    assert_eq!(
        recent,
        [
            ("no attachment".to_owned(), "plain".to_owned()),
            ("an image".to_owned(), "A receipt.".to_owned())
        ]
    );
    w.ok("entity.retitle", json!({ "id": photo, "title": "River" }));
    let stored = w.vault().chat_thread(&thread).unwrap().unwrap();
    assert_eq!(stored.messages[0].attachments[0].label, "River");
    // Purged, no column holds its title and the thread reopens with the tombstone.
    w.ok("entity.trash", json!({ "id": photo }));
    w.ok("entity.purge", json!({ "id": photo }));
    for column in ["text"] {
        for held in w.strings(
            &format!("SELECT {column} FROM message WHERE thread_id = ?1"),
            &[&thread],
        ) {
            assert!(
                !held.contains("River") && !held.contains("Truckee"),
                "{held}"
            );
        }
    }
    let stored = w.vault().chat_thread(&thread).unwrap().unwrap();
    assert_eq!(
        stored.messages[0].attachments[0].label,
        centraid_vault::chat::DELETED_PHOTO
    );
    assert_eq!(
        stored.messages[0].attachments[1].label,
        "Tahoe packing list"
    );
    // Deleting the thread removes every row.
    w.ok("entity.trash", json!({ "id": thread }));
    w.ok("entity.purge", json!({ "id": thread }));
    for table in ["message", "message_part"] {
        assert_eq!(
            count(&w, &format!("SELECT count(*) FROM {table}"), &[]),
            0,
            "{table}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// 4. Attachments
// ---------------------------------------------------------------------------------------------

/// A document row the way its lane will write it: an entity, its bytes and the words read from them.
fn document(w: &World, title: &str, media_type: &str, text: &str) -> String {
    let id = w.bare(Kind::Document, title, None);
    let hash = format!(
        "{:0>64}",
        format!("{:x}", id.len() + title.len() + text.len())
    );
    w.commit(|tx| {
        let c = tx.connection();
        c.execute("INSERT OR IGNORE INTO blob (hash, size) VALUES (?1, 10)", [common::bind_param(&hash)])?;
        c.execute(
            "UPDATE document SET blob = ?2, media_type = ?3 WHERE id = ?1",
            [common::bind_param(&id), common::bind_param(&hash), common::bind_param(media_type)],
        )?;
        c.execute(
            "INSERT OR IGNORE INTO derivative (blob, variant, text, created_at) VALUES (?1, 'text', ?2, ?3)",
            [common::bind_param(&hash), common::bind_param(text), rusqlite::types::Value::Integer(centraid_vault::time::recurrence::parse_instant_ms(AT).expect("an instant"))],
        )?;
        Ok(())
    });
    id
}

#[test]
fn an_attachment_is_a_photo_a_document_or_an_image_and_names_only_its_own() {
    let w = world("chat_forms");
    let photo = w.bare(Kind::Photo, "", None);
    let doc = w.bare(Kind::Document, "Notes", None);
    let saved = w.ok(
        "thread.save_turn",
        json!({ "turn": { "question": { "text": "all three", "attachments": [
            { "form": "photo", "entity_id": photo },
            { "form": "document", "entity_id": doc }] },
            "answer": answered("ok") } }),
    );
    let thread = saved["thread_id"].as_str().unwrap();
    let saved = w.ok(
        "thread.save_turn",
        json!({ "thread_id": thread, "turn": { "question": { "text": "an image", "attachments": [
            { "form": "image", "label": "receipt", "thumbnail_data_uri": PIXEL_A }] },
            "answer": answered("ok") } }),
    );
    assert_eq!(saved["user_ordinal"], 2);
    let forms = w.strings(
        "SELECT form || ':' || (entity_id IS NOT NULL) || ':' || (thumb IS NOT NULL)
           FROM message_part WHERE part = 'attachment' AND thread_id = ?1 ORDER BY ordinal, position",
        &[thread],
    );
    assert_eq!(forms, ["photo:1:0", "document:1:0", "image:0:1"]);
    // Only an image stores a label: a photo's and a document's are read live.
    assert_eq!(
        w.strings(
            "SELECT form || ':' || ifnull(label, '-') FROM message_part
              WHERE part = 'attachment' AND thread_id = ?1 ORDER BY ordinal, position",
            &[thread]
        ),
        ["photo:-", "document:-", "image:receipt"]
    );
    // The thumbnail is a rented blob: a row, a file, and a renter.
    let thumb: String = w.one(
        "SELECT thumb FROM message_part WHERE part = 'attachment' AND form = 'image'",
        &[],
    );
    assert!(on_disk(&w, &thumb));
    assert_eq!(
        count(&w, "SELECT count(*) FROM blob WHERE hash = ?1", &[&thumb]),
        1
    );

    let attach = |attachment: Value| {
        w.refused(
            "thread.save_turn",
            json!({ "turn": { "question": { "text": "q", "attachments": [attachment] },
                    "answer": answered("a") } }),
        )
    };
    // A photo's id is not a document and the reverse; each names only its own.
    assert!(attach(json!({ "form": "photo", "entity_id": doc })).contains("not a photo"));
    assert!(attach(json!({ "form": "document", "entity_id": photo })).contains("not a document"));
    for bad in [
        json!({ "form": "image", "label": "n" }),
        json!({ "form": "image", "thumbnail_data_uri": PIXEL_A }),
        json!({ "form": "image", "label": "n", "entity_id": photo, "thumbnail_data_uri": PIXEL_A }),
        json!({ "form": "photo" }),
        json!({ "form": "photo", "label": "n", "entity_id": photo }),
        json!({ "form": "photo", "entity_id": photo, "thumbnail_data_uri": PIXEL_A }),
        json!({ "form": "document", "label": "n", "entity_id": doc }),
        json!({ "form": "image", "label": "n", "thumbnail_data_uri": "data:text/plain;base64,AAAA" }),
    ] {
        assert!(
            attach(bad.clone()).contains("An attachment")
                || attach(bad.clone()).contains("data URI"),
            "{bad}"
        );
    }
}

#[test]
fn a_trashed_attachment_reads_as_lost_and_a_purged_one_leaves_the_pointer_empty() {
    let w = world("chat_label");
    let doc = document(&w, "Notes", "text/plain", "some words");
    let saved = w.ok(
        "thread.save_turn",
        json!({ "turn": { "question": { "text": "read it", "attachments": [
            { "form": "document", "entity_id": doc }] },
            "answer": answered("ok") } }),
    );
    let thread = saved["thread_id"].as_str().unwrap();
    let stored = w.vault().chat_thread(thread).unwrap().unwrap();
    assert_eq!(
        stored.messages[0].attachments[0].entity_id.as_deref(),
        Some(doc.as_str())
    );
    assert_eq!(stored.messages[0].attachments[0].label, "Notes");
    // The chat may read the document it was handed.
    assert!(matches!(
        w.vault().attachment_document(&doc).unwrap(),
        centraid_vault::chat::DocumentSource::Text { .. }
    ));
    // Trashed, it reads as lost and the row still names it; purged, the engine sets the pointer to
    // NULL and nothing of its title is left.
    w.ok("entity.trash", json!({ "id": doc }));
    let stored = w.vault().chat_thread(thread).unwrap().unwrap();
    assert_eq!(stored.messages[0].attachments[0].entity_id, None);
    assert_eq!(
        stored.messages[0].attachments[0].label,
        centraid_vault::chat::DELETED_DOCUMENT
    );
    assert_eq!(
        count(
            &w,
            "SELECT count(*) FROM message_part WHERE part = 'attachment' AND entity_id = ?1",
            &[&doc]
        ),
        1
    );
    assert!(matches!(
        w.vault().attachment_document(&doc).unwrap(),
        centraid_vault::chat::DocumentSource::Missing
    ));
    w.ok("entity.restore", json!({ "id": doc }));
    assert_eq!(
        w.vault().chat_thread(thread).unwrap().unwrap().messages[0].attachments[0].label,
        "Notes"
    );
    w.ok("entity.trash", json!({ "id": doc }));
    w.ok("entity.purge", json!({ "id": doc }));
    assert_eq!(
        count(
            &w,
            "SELECT count(*) FROM message_part WHERE part = 'attachment' AND thread_id = ?1 AND entity_id IS NULL AND label IS NULL",
            &[thread]
        ),
        1
    );
    assert_eq!(
        count(&w, "SELECT count(*) FROM thread WHERE id = ?1", &[thread]),
        1
    );
}

#[test]
fn a_thumbnail_is_kept_while_its_chat_lives_and_released_when_it_is_purged() {
    let w = world("chat_thumb");
    let saved = w.ok(
        "thread.save_turn",
        json!({ "turn": { "question": { "text": "keep this", "attachments": [
            { "form": "image", "label": "pic", "thumbnail_data_uri": PIXEL_A }] },
            "answer": answered("kept") } }),
    );
    let thread = saved["thread_id"].as_str().unwrap().to_owned();
    let thumb: String = w.one(
        "SELECT thumb FROM message_part WHERE part = 'attachment'",
        &[],
    );
    assert!(on_disk(&w, &thumb));
    // Nothing collects what a chat rents, whether the chat is live or in the trash.
    assert!(hashes(&w.ok("blob.collect", json!({}))["released"]).is_empty());
    w.ok("entity.trash", json!({ "id": thread }));
    assert!(hashes(&w.ok("blob.collect", json!({}))["released"]).is_empty());
    assert!(
        on_disk(&w, &thumb),
        "a chat in the trash keeps its thumbnail"
    );
    w.ok("entity.restore", json!({ "id": thread }));
    assert!(on_disk(&w, &thumb));
    assert_eq!(count(&w, "SELECT count(*) FROM blob", &[]), 1);
    // Purged, it goes: the row, the file, and the answer says which.
    w.ok("entity.trash", json!({ "id": thread }));
    let purged = w.ok("entity.purge", json!({ "id": thread }));
    assert_eq!(hashes(&purged["released"]), vec![thumb.clone()]);
    assert!(!on_disk(&w, &thumb));
    assert_eq!(count(&w, "SELECT count(*) FROM blob", &[]), 0);
}

#[test]
fn a_revised_turn_keeps_the_thumbnail_of_the_version_it_came_after() {
    let w = world("chat_regenerate");
    let with = |thumb: &str| {
        json!({ "turn": { "question": { "text": "q", "attachments": [
            { "form": "image", "label": "pic", "thumbnail_data_uri": thumb }] },
            "answer": answered("a") } })
    };
    let saved = w.ok("thread.save_turn", with(PIXEL_A));
    let thread = saved["thread_id"].as_str().unwrap().to_owned();
    let old: String = w.one(
        "SELECT thumb FROM message_part WHERE part = 'attachment'",
        &[],
    );
    let mut again = with(PIXEL_B);
    again["thread_id"] = json!(thread);
    again["revise_last"] = json!(true);
    let saved = w.ok("thread.save_turn", again);
    assert!(hashes(&saved["released"]).is_empty());
    assert!(
        on_disk(&w, &old),
        "the earlier version still rents its thumbnail"
    );
    assert_eq!(
        count(
            &w,
            "SELECT count(*) FROM message_part WHERE part = 'attachment'",
            &[]
        ),
        2
    );
    w.ok("entity.trash", json!({"id": thread}));
    let purged = w.ok("entity.purge", json!({"id": thread}));
    assert_eq!(hashes(&purged["released"]).len(), 2);
    assert!(
        !on_disk(&w, &old),
        "a purge releases every version's thumbnail"
    );
}

// ---------------------------------------------------------------------------------------------
// 5. The assistant's changes are the assistant's in history
// ---------------------------------------------------------------------------------------------

#[test]
fn a_change_the_assistant_makes_is_the_assistants_in_history() {
    let w = world("chat_actor");
    let note = w.ok("note.create", json!({ "title": "One", "body": "b" }))["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let retitle = |title: &str, by_assistant: bool| {
        w.scratch.clock.advance_ms(1_000);
        let mut command = Command::new("entity.retitle", json!({ "id": note, "title": title }));
        if by_assistant {
            // The chat's door says who acts; the command's name and input never do.
            command = command.by("assist");
        }
        let outcome = w
            .vault()
            .execute(&w.registry, &Principal::owner("phone"), &command)
            .expect("runs");
        assert_eq!(
            outcome.status,
            CommandStatus::Executed,
            "{:?}",
            outcome.detail
        );
    };
    retitle("Two", false);
    retitle("Three", true);
    retitle("Four", false);
    let actors = w.strings(
        "SELECT actor FROM revision WHERE entity_id = ?1 ORDER BY seq",
        &[&note],
    );
    assert_eq!(
        actors.iter().filter(|actor| *actor == "assistant").count(),
        1,
        "{actors:?}"
    );
    assert_eq!(
        actors.last().map(String::as_str),
        Some("member"),
        "{actors:?}"
    );
    // `cause` is a diagnostic: nothing reads whose change it was from a prefix of it.
    assert_eq!(
        count(
            &w,
            "SELECT count(*) FROM revision WHERE cause LIKE 'assist%'",
            &[]
        ),
        0
    );
}

// ---------------------------------------------------------------------------------------------
// 6. Search
// ---------------------------------------------------------------------------------------------

#[test]
fn search_finds_a_chat_by_its_title_and_the_members_words_never_the_assistants() {
    let w = world("chat_search");
    let thread = chat(&w, "invoices from the plumber");
    assert!(finds(&w, "plumber", &thread));
    let thread = turn(&w, None, "second chat", answered("zanzibar"))["thread_id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        !finds(&w, "zanzibar", &thread),
        "the assistant's words are not indexed (R-1097-22)"
    );
    // A later turn is found, and a rename moves the hit.
    turn(&w, Some(&thread), "and the electrician", answered("ok"));
    assert!(finds(&w, "electrician", &thread));
    w.ok(
        "entity.retitle",
        json!({ "id": thread, "title": "Home repairs" }),
    );
    assert!(finds(&w, "repairs", &thread));
    // A chat in the trash is found by nothing; purged, by nothing either.
    w.ok("entity.trash", json!({ "id": thread }));
    for word in ["repairs", "electrician", "second"] {
        assert!(!finds(&w, word, &thread), "{word}");
    }
    w.ok("entity.purge", json!({ "id": thread }));
    assert_eq!(
        count(
            &w,
            "SELECT count(*) FROM search WHERE search MATCH '\"electrician\"'",
            &[]
        ),
        0
    );
}

#[test]
fn a_long_first_question_names_the_chat_by_whole_words() {
    let title = centraid_vault::chat::title_of;
    assert_eq!(title("weekend\n plans"), "weekend plans");
    assert_eq!(
        title("When does my passport expire, and what do I need to bring to renew it?"),
        "When does my passport expire, and what do I need to bring to…"
    );
    assert_eq!(
        title("What should I pack for the weekend in Lisbon with my family, please"),
        "What should I pack for the weekend in Lisbon with my family…"
    );
    assert_eq!(title(&"a".repeat(80)), format!("{}…", "a".repeat(60)));
    assert_eq!(title(&"a".repeat(60)), "a".repeat(60));
}

#[test]
fn a_tap_on_an_answers_own_button_is_kept_and_only_an_answer_takes_one() {
    let w = world("chat_revise_reply");
    let ravi = w.bare(Kind::Person, "Ravi Kumar", None);
    let shah = w.bare(Kind::Person, "Ravi Shah", None);
    let saved = turn(
        &w,
        None,
        "when is ravi's birthday",
        json!({ "outcome": "answered", "text": "Which Ravi?",
            "reply": { "kind": "which", "name": "Ravi" }, "cards": [card(&ravi), card(&shah)] }),
    );
    let thread = saved["thread_id"].as_str().unwrap();
    let revise = |ordinal: i64| {
        json!({ "thread_id": thread, "assistant_ordinal": ordinal,
            "reply": { "kind": "which", "name": "Ravi", "picked": 1 }, "text": "Ravi Shah." })
    };
    w.ok("thread.revise_reply", revise(1));
    let message = &w.vault().chat_thread(thread).unwrap().unwrap().messages[1];
    assert_eq!(message.text, "Ravi Shah.");
    assert_eq!(
        serde_json::from_str::<Value>(message.reply.as_deref().unwrap()).unwrap()["picked"],
        1
    );
    assert_eq!(message.cards.len(), 2);
    w.refused("thread.revise_reply", revise(0));
    turn(&w, Some(thread), "hello", answered("Hello."));
    w.refused("thread.revise_reply", revise(3));
}
