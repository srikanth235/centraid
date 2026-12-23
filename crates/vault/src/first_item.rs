//! THE MEMBER'S FIRST ITEM: O(1) read of `vault.first_member_item_at`, stamped once on the first
//! non-starter member write.

use rusqlite::OptionalExtension;

use crate::file::Vault;

/// The timestamp (an ISO string) of the member's first non-starter item, or `None` for a vault
/// that holds nothing of theirs yet.
///
/// A READ THAT FAILS IS LOGGED AND READ AS NONE: this answers a status line and a prompt that waits
/// for a first item, and failing the whole status page over it would cost more than a prompt that
/// comes one read later.
#[must_use]
pub fn first_item_at(vault: &Vault) -> Option<String> {
    match read_first_item_at(vault) {
        Ok(at) => at,
        Err(error) => {
            tracing::warn!(%error, "the member's first item could not be read");
            None
        }
    }
}

/// [`first_item_at`] for a caller that must tell a failed read from a vault with nothing in it.
///
/// # Errors
/// SQLite's own.
pub fn read_first_item_at(vault: &Vault) -> crate::error::Result<Option<String>> {
    vault.read(|connection| {
        Ok(connection
            .query_row(
                "SELECT first_member_item_at FROM vault WHERE id = 1",
                [],
                |row| {
                    Ok(row
                        .get::<_, Option<i64>>(0)?
                        .map(crate::clock::format_iso_ms))
                },
            )
            .optional()?
            .flatten())
    })
}
