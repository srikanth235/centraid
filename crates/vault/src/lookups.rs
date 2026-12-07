//! The lookup tables are fixed (#1214, K2): only a migration rung writes them.
//!
//! A growing vocabulary is a seeded lookup table, so that adding a value is an `INSERT` in a later
//! rung, `user_version` moves, and an older build refuses the file (`DowngradeRefused`). That only
//! holds if nothing else writes one: a value that arrived outside a rung would reach an older build
//! with no version to refuse it by. A migration runs on the connection before it is wrapped
//! ([`crate::file`]), so [`install`] puts a TEMP trigger on each lookup table of the wrapped
//! connection and every write the vault makes afterwards, through a command or raw SQL, is refused.

use rusqlite::Connection;

use crate::error::Result;

/// Every lookup table of the baseline, and the shape tables that are vocabularies like them
/// (`edge_shape` says which kinds a relation joins, `home_shape` which kind sits in which).
/// `tests/lookups.rs` holds this list to the founded file.
pub const LOOKUP_TABLES: [&str; 14] = [
    "entity_kind",
    "vocab",
    "home_shape",
    "concept_kind",
    "arrival_via_kind",
    "origin_system",
    "source_shape",
    "derivative_variant",
    "person_date_kind",
    "reminder_target",
    "health_metric",
    "edge_shape",
    "locker_builtin_field",
    "relation_inverse",
];

/// The sentence a refused write carries.
pub const REFUSAL: &str = "a lookup table is written only by a migration";

/// Refuse every write to a lookup table on this connection via SQLite's authorizer hook.
pub(crate) fn install(connection: &mut Connection) -> Result<()> {
    connection.authorizer(Some(|ctx: rusqlite::hooks::AuthContext<'_>| {
        if ctx.database_name == Some("main") {
            let denied = match ctx.action {
                rusqlite::hooks::AuthAction::Insert { table_name }
                | rusqlite::hooks::AuthAction::Update { table_name, .. }
                | rusqlite::hooks::AuthAction::Delete { table_name } => {
                    LOOKUP_TABLES.contains(&table_name)
                }
                _ => false,
            };
            if denied {
                return rusqlite::hooks::Authorization::Deny;
            }
        }
        rusqlite::hooks::Authorization::Allow
    }))?;
    Ok(())
}
