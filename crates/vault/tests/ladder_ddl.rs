//! `contracts/schema/vault-ddl.sql` is the schema a NEW VAULT GETS (#1029).
//!
//! It is the `sqlite_master` of a vault founded at the ladder head, every rung
//! run in order, exactly as `Vault::create` runs them.
//!
//! A fixture nobody regenerates is a lie with a filename, so this test founds a
//! vault in a scratch directory and re-renders the fixture in memory from its
//! live schema, exactly as `bin/export-ladder-ddl` does, and diffs.

use centraid_ontology::scratch::repo_root;
use centraid_vault::migrations::render_ladder_ddl;

/// The first differing line of two texts, as a message a reviewer can act on.
///
/// The same shape as `crates/ontology/tests/fixtures.rs`'s, and deliberately a
/// second copy: the two crates do not share a test-support crate, and a
/// `assert_eq!` over two 20,000-line strings prints something nobody reads.
fn first_difference(expected: &str, actual: &str) -> Option<String> {
    let mut expected_lines = expected.lines().enumerate();
    let mut actual_lines = actual.lines();
    loop {
        match (expected_lines.next(), actual_lines.next()) {
            (None, None) => return None,
            (Some((index, left)), Some(right)) if left != right => {
                return Some(format!(
                    "line {}:\n  fixture: {left}\n  live:    {right}",
                    index + 1
                ));
            }
            (Some((index, left)), None) => {
                return Some(format!(
                    "the fixture has {} extra line(s), first: {left}",
                    { expected.lines().count() - index }
                ));
            }
            (None, Some(right)) => {
                return Some(format!("the live schema has extra line(s), first: {right}"));
            }
            (Some(_), Some(_)) => {}
        }
    }
}

#[test]
fn the_ddl_fixture_still_describes_what_a_new_vault_founds() {
    let live = render_ladder_ddl().expect("the DDL renders");
    let fixture = std::fs::read_to_string(repo_root().join("contracts/schema/vault-ddl.sql"))
        .expect("the DDL fixture is committed");
    assert_eq!(
        first_difference(&fixture, &live),
        None,
        "regenerate with: cargo run -p centraid-vault --bin export-ladder-ddl \
         > contracts/schema/vault-ddl.sql"
    );
}

#[test]
fn the_ddl_fixture_is_not_vacuous() {
    // A fixture that rendered to its header alone would compare equal to a
    // vault with no schema, which is the one way this gate could pass for free.
    let fixture = std::fs::read_to_string(repo_root().join("contracts/schema/vault-ddl.sql"))
        .expect("the DDL fixture is committed");
    let statements = fixture.matches("\nCREATE ").count();
    assert!(
        statements > 80,
        "only {statements} statements in the fixture"
    );
    for object in [
        "CREATE TABLE entity ",
        "CREATE TABLE edge ",
        "CREATE TABLE entity_kind ",
        "CREATE TABLE mention ",
        "entity_kind_is_fixed",
        "edge_has_a_shape",
        "revision_is_history",
        "CREATE TABLE action_key ",
        "CREATE TABLE locker_key ",
    ] {
        assert!(fixture.contains(object), "`{object}` is not in the fixture");
    }
    // The derived tables are the index file's own ladder (A15), never the vault's.
    for derived in [
        "CREATE VIRTUAL TABLE search ",
        "CREATE TABLE alert ",
        "geo USING rtree",
    ] {
        assert!(
            !fixture.contains(derived),
            "`{derived}` is in the vault's fixture"
        );
    }
}

#[test]
fn nothing_the_model_deleted_is_founded() {
    let fixture = std::fs::read_to_string(repo_root().join("contracts/schema/vault-ddl.sql"))
        .expect("the DDL fixture is committed");
    for gone in [
        "core_entity",
        "core_party",
        "core_tag",
        "core_link",
        "command_definition",
        "access_receipt",
        "CREATE TABLE receipt",
        "CREATE TABLE journal",
        "journal_is_evidence",
        "phone_link",
        "social_thread",
        "fts_core_party",
        "blob_staging",
        "CREATE TABLE link ",
        "CREATE TABLE snooze ",
        "CREATE TABLE transfer ",
    ] {
        assert!(
            !fixture.contains(gone),
            "`{gone}` belongs to the model #1135 replaced and a new vault no longer founds it"
        );
    }
}
