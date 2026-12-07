//! WHAT REPLACED THE SESSION CAPTURE: an `update_hook`
//! ([#1029](https://github.com/srikanth235/centraid/issues/1029) §1).
//!
//! The commit guard used to open one SQLite session per replicated table,
//! decode each changeset inside the transaction and write a full row image per
//! change into `replica_log`. All of that existed so a SEAT could apply the
//! log page by page, and there is no seat (#1029 §6) — but one thing it
//! produced is what the product actually needs: **which tables a commit
//! touched**, so a screen knows to re-read.
//!
//! `CommitResult::tables` now comes from a rusqlite `update_hook` installed for
//! the length of the commit. Two claims, and each is a way this could be
//! wrong:
//!
//! 1. A commit that edited one table reports **that table only** — a hook that
//!    leaked across commits, or reported every table it had ever seen, would
//!    make every write redraw every screen.
//! 2. A commit that **rolled back reports nothing** — a screen redrawn from a
//!    transaction that did not happen is the failure mode the whole
//!    never-drop-a-change-event design exists to avoid, wearing the opposite
//!    face.
//!
//! The running row census that stood beside these (#1029 F4) is retired: a
//! backup counts rows on its own scratch copy of the file, off the request
//! path ([#1080](https://github.com/srikanth235/centraid/issues/1080)).

use crate::common;

/// One table edited reports that table, and reports it once.
#[test]
fn a_commit_that_edits_one_table_reports_that_table_only() {
    let scratch = common::Scratch::founded("census-one").expect("a vault is founded");
    // The first member item also stamps `vault.first_member_item_at`, which is a change a screen
    // reads; a commit before it makes the one measured below an ordinary one.
    let prime = scratch.vault.ids().next();
    scratch
        .vault
        .commit(|tx| {
            common::add_person(tx, &prime, "Prime", "2026-01-01T00:00:00.000Z")?;
            Ok(())
        })
        .expect("the first member item lands");
    let one = scratch.vault.ids().next();
    let outcome = scratch
        .vault
        .commit(|tx| {
            tx.set_producer("test.one-table");
            common::add_person(tx, &one, "One", "2026-01-01T00:00:00.000Z")?;
            Ok(())
        })
        .expect("the commit lands");

    // `entity` too, and that is CORRECT rather than noise: a person is an entity
    // and its kind row, written in this commit, and a screen reading entities
    // has to re-read. What must NOT be here is the search index, the write counter or a
    // table this commit never touched.
    assert!(
        outcome.tables.contains(&"person".to_owned()),
        "{:?}",
        outcome.tables
    );
    assert!(
        outcome
            .tables
            .iter()
            .all(|table| table == "person" || table == "entity"),
        "the census named a table the commit did not write: {:?}",
        outcome.tables
    );
    assert!(outcome.rows >= 1, "at least the inserted row was seen");

    // AND THE NEXT COMMIT STARTS FROM EMPTY. A hook left installed, or a
    // census not cleared, would make this one report `person` as well.
    let second = scratch
        .vault
        .commit(|tx| {
            tx.set_producer("test.other-table");
            // A SECOND TABLE WITH NO HASH COLUMN, no foreign key and no
            // trigger, deliberately.
            tx.connection().execute(
                "INSERT INTO locker_key (key_id, created_at) VALUES ('one', 1767225600000)",
                [],
            )?;
            Ok(())
        })
        .expect("the second commit lands");
    assert!(
        !second.tables.contains(&"person".to_owned()),
        "the first commit's tables leaked into the second: {:?}",
        second.tables
    );
    assert!(
        second.tables.contains(&"locker_key".to_owned()),
        "{:?}",
        second.tables
    );
}

/// A commit that fails reports nothing, and leaves nothing behind for the next
/// one to report.
#[test]
fn a_rollback_reports_nothing_and_does_not_leak_into_the_next_commit() {
    let scratch = common::Scratch::founded("census-rollback").expect("a vault is founded");
    let refusal = scratch.vault.commit(|tx| {
        tx.set_producer("test.rolled-back");
        common::add_person(tx, "p-gone", "Gone", "2026-01-01T00:00:00.000Z")?;
        Err::<(), _>(centraid_vault::VaultError::Invariant {
            context: "the body refuses after writing".to_owned(),
        })
    });
    assert!(refusal.is_err(), "the commit was supposed to fail");

    // The row is not there …
    let parties: i64 = scratch
        .vault
        .read(|connection| {
            Ok(connection.query_row(
                "SELECT COUNT(*) FROM entity WHERE id = ?1",
                [common::bind_id("p-gone")],
                |row| row.get(0),
            )?)
        })
        .expect("the count reads");
    assert_eq!(parties, 0, "the rollback did not roll back");

    // … and the census of the NEXT commit does not carry the rolled-back
    // table. This is the assertion that would fail on a hook left installed
    // across the ROLLBACK, which is the shape of the session-extension bug the
    // old guard had to work around by dropping its sessions first.
    let after = scratch
        .vault
        .commit(|tx| {
            tx.set_producer("test.after-rollback");
            tx.connection().execute(
                "INSERT INTO locker_key (key_id, created_at) VALUES ('after', 1767225600000)",
                [],
            )?;
            Ok(())
        })
        .expect("the vault still works");
    assert!(
        !after.tables.contains(&"person".to_owned()),
        "the rolled-back commit's tables leaked into the next one: {:?}",
        after.tables
    );
    assert!(
        after.tables.contains(&"locker_key".to_owned()),
        "{:?}",
        after.tables
    );
}

/// A TABLE DECLARED `WITHOUT ROWID` IS STILL A TABLE A SCREEN READS. SQLite's `update_hook` never
/// fires for one, so a commit that wrote only `measurement` (Health's `record-days`) reported an
/// empty census and no screen redrew (#1135).
#[test]
fn a_commit_that_writes_a_without_rowid_table_reports_it() {
    let scratch = common::Scratch::founded("census-without-rowid").expect("a vault is founded");
    let days = scratch.vault.ids().next();
    scratch
        .vault
        .commit(|tx| {
            common::add_person(tx, &days, "Days", "2026-01-01T00:00:00.000Z")?;
            Ok(())
        })
        .expect("a person lands");

    let outcome = scratch
        .vault
        .commit(|tx| {
            tx.connection().execute(
                "INSERT INTO measurement (person_id, day, metric, manual_value)
                 VALUES (?1, '2026-01-01', 'steps', 8000)",
                [common::bind_param(&days)],
            )?;
            Ok(())
        })
        .expect("the measurement lands");
    assert_eq!(outcome.tables, vec!["measurement".to_owned()]);
    assert_eq!(outcome.rows, 1);

    // An update and a delete are changes too, and the next commit starts from empty.
    let changed = scratch
        .vault
        .commit(|tx| {
            tx.connection().execute(
                "UPDATE measurement SET manual_value = 9000 WHERE person_id = ?1",
                [common::bind_param(&days)],
            )?;
            tx.connection().execute(
                "DELETE FROM measurement WHERE person_id = ?1",
                [common::bind_param(&days)],
            )?;
            Ok(())
        })
        .expect("the measurement changes");
    assert_eq!(changed.tables, vec!["measurement".to_owned()]);
    assert_eq!(changed.rows, 2);

    // A rollback leaves nothing for the next commit to report.
    let refusal = scratch.vault.commit(|tx| {
        tx.connection().execute(
            "INSERT INTO measurement (person_id, day, metric, manual_value)
             VALUES (?1, '2026-01-02', 'steps', 1)",
            [common::bind_param(&days)],
        )?;
        Err::<(), _>(centraid_vault::VaultError::Invariant {
            context: "the body refuses after writing".to_owned(),
        })
    });
    assert!(refusal.is_err());
    let after = scratch
        .vault
        .commit(|tx| {
            tx.connection().execute(
                "INSERT INTO locker_key (key_id, created_at) VALUES ('after', 1767225600000)",
                [],
            )?;
            Ok(())
        })
        .expect("the vault still works");
    assert_eq!(after.tables, vec!["locker_key".to_owned()]);
}
