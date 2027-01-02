//! The launch tidy: what a vault does once, right after it opens, to finish
//! what the last run could not ([#1146](https://github.com/srikanth235/centraid/issues/1146)).
//!
//! Two passes, each **bounded** so a caller can run them off the request path
//! in batches and hold the vault only for one batch at a time:
//!
//! - [`Vault::empty_overdue_trash`] purges what has waited out its window. Until
//!   it runs, an overdue row is a trashed row like any other: nothing hides it
//!   and `entity.restore` still brings it back.
//! - [`Vault::sweep_unclaimed_files`] deletes the files in the byte store that no
//!   `blob` row claims: the debris of a command that failed after the stage door
//!   stored its bytes, or of a delete that could not remove its file.
//!
//! **The sweep never takes a file a staging owns.** The stage door stores bytes
//! before any command names them, so for a moment a good file has no row. A
//! file is swept only if it is older than `before`, the instant this process
//! started: anything staged since is newer, and staging an identical file
//! again refreshes the older file's time (`centraid_blobs::ByteStore`).

use std::path::Path;
use std::time::SystemTime;

use crate::commands::{Command, CommandStatus, Registry};
use crate::error::{Result, VaultError};
use crate::file::Vault;

/// What one bounded pass of the trash did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Emptied {
    /// Entities purged, the ones that went with them included.
    pub purged: usize,
    /// More is overdue than this pass took: run another.
    pub more: bool,
    /// The next step collects released bytes (pass it back to
    /// [`Vault::empty_overdue_trash_step`]) and purges nothing.
    pub collecting: bool,
    /// Opaque position for the next bounded trash scan, when a limited maintenance batch stopped
    /// before the end of the due rows. An empty string resets the scan after a completed pass.
    pub next: Option<String>,
}

/// How many blobs one step of the pass collects: about the call budget's order of size.
const COLLECT_PIECE: usize = 300;

const COLLECTION_PENDING: &str = "collect-pending";

/// A launch may stop between the last purge and the last collection batch. Remember that
/// work before committing the purge, even if no overdue record will remain to trigger it.
/// A rollback can leave the empty marker behind. Rechecking references is safe on retry.
pub(crate) fn defer_collection(vault: &Path) -> Result<()> {
    let pending = vault.with_added_extension(COLLECTION_PENDING);
    if !pending.try_exists()? {
        std::fs::File::create_new(&pending)?.sync_all()?;
        crate::file::sync_directory(&pending)?;
    }
    Ok(())
}

/// What one bounded sweep of the byte store did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Swept {
    /// The hashes whose files were deleted.
    pub removed: Vec<String>,
    /// Where the next sweep resumes (pass it as `after`), or `None` when the
    /// store has been looked through to its end.
    pub next: Option<String>,
}

impl Vault {
    /// Purge at most `limit` of the entities whose `purge_at` has passed, as
    /// `entity.empty_trash` does for the member: the same command, the same
    /// release of bytes, in one commit.
    ///
    /// # Errors
    /// The command's own refusal or failure.
    pub fn empty_overdue_trash(&self, registry: &Registry, limit: usize) -> Result<Emptied> {
        self.empty_overdue_trash_step(registry, limit, false)
    }

    /// One step of the pass: [`Self::empty_overdue_trash`] when `collecting` is false, and once
    /// the entities are all purged, the collecting of the bytes they let go of, a piece of
    /// `COLLECT_PIECE` blobs per step. The caller passes `collecting` back as the last step
    /// answered it, until `more` is false.
    ///
    /// **Why the pass collects at its end and not in each batch.** Collecting is one walk of
    /// every blob in the library; a batch of five that did it held the vault for the whole
    /// library each time, and one big collect at the end held it for every byte released at
    /// once. Two thousand overdue photographs showed both when it was timed by hand; `crates/core/tests/year3_writes.rs` runs the pass at that size.
    ///
    /// # Errors
    /// The command's own refusal or failure.
    pub fn empty_overdue_trash_step(
        &self,
        registry: &Registry,
        limit: usize,
        collecting: bool,
    ) -> Result<Emptied> {
        self.empty_overdue_trash_step_with_cursor(registry, limit, collecting, None)
    }

    /// One bounded trash step starting after an opaque cursor returned by the previous step.
    /// `None` begins a pass; `Some("")` begins again after a scan completed with deferred rows.
    ///
    /// # Errors
    /// The command's own refusal or failure.
    pub fn empty_overdue_trash_step_with_cursor(
        &self,
        registry: &Registry,
        limit: usize,
        collecting: bool,
        after: Option<&str>,
    ) -> Result<Emptied> {
        let owner = crate::Principal::owner("launch");
        // A CLOCK FAR FROM THE VAULT'S LAST COMMIT PURGES NOTHING and writes nothing (#1191, V19):
        // it would read the whole trash as overdue, and a purge is for ever. The pass resumes on
        // one where the clock is within `CLOCK_BOUND_DAYS` of the last commit.
        if !self.read(|connection| crate::clock::is_credible(connection, self.clock().now_ms()))? {
            return Ok(Emptied::default());
        }
        let pending = self.path().with_added_extension(COLLECTION_PENDING);
        if !collecting {
            // THE COMMON LAUNCH FINDS NOTHING OVERDUE, and then writes nothing: one
            // indexed read (`entity_purge`) instead of a commit.
            let now_ms = self.clock().now_ms();
            let due: bool = self.read(|connection| {
                Ok(connection.query_row(
                    "SELECT EXISTS (SELECT 1 FROM entity WHERE purge_at <= ?1)",
                    [now_ms],
                    |row| row.get(0),
                )?)
            })?;
            if !due {
                return self.collect_trash_piece(&pending, 0);
            }
            let mut input = serde_json::json!({
                "due_only": true,
                "limit": limit.max(1),
                "defer_collect": true
            });
            if let Some(after) = after.filter(|after| !after.is_empty()) {
                input["after"] = serde_json::json!(after);
            }
            let outcome =
                self.execute(registry, &owner, &Command::new("entity.empty_trash", input))?;
            Self::executed(&outcome, "the launch pass of the trash was refused")?;
            let purged = outcome
                .output
                .get("purged")
                .and_then(serde_json::Value::as_u64)
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or(0);
            let more = outcome
                .output
                .get("more")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let next = outcome
                .output
                .get("next")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned);
            if more {
                return Ok(Emptied {
                    purged,
                    more,
                    collecting: false,
                    next,
                });
            }
            return self.collect_trash_piece(&pending, purged);
        }
        self.collect_trash_piece(&pending, 0)
    }

    fn collect_trash_piece(&self, pending: &Path, purged: usize) -> Result<Emptied> {
        let before = match std::fs::metadata(pending) {
            Ok(metadata) => metadata.modified()?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Emptied {
                    purged,
                    ..Emptied::default()
                });
            }
            Err(error) => return Err(error.into()),
        };
        let more = self
            .commit(|tx| {
                tx.set_producer("blob.collect");
                let released = crate::blob::collect_up_to(tx.connection(), COLLECT_PIECE)?;
                for hash in &released {
                    // Importing identical bytes again refreshes their mtime. The file can already
                    // belong to a new staging whose owner has not been committed yet. Let the next
                    // launch's file sweep decide if such a staging was abandoned.
                    if let Some(store) = self.blobs()
                        && let Ok(Some(path)) = store.path_of(hash)
                        && std::fs::metadata(path)
                            .and_then(|m| m.modified())
                            .is_ok_and(|t| t < before)
                    {
                        tx.defer_blob_release(hash);
                    }
                }
                Ok(released.len() >= COLLECT_PIECE)
            })?
            .value;
        if !more {
            std::fs::remove_file(pending)?;
        }
        Ok(Emptied {
            purged,
            more,
            collecting: more,
            next: None,
        })
    }

    pub fn compact_search(&self) -> Result<()> {
        crate::index::merge(&self.connection())
    }

    /// Compact redundant older revisions into bounded keyframes for at most `limit` entities
    /// starting after `after`, preserving the newest window, keyframe checkpoints, and elided
    /// note-body anchors under `secure_delete = ON` without running `VACUUM`.
    ///
    /// # Errors
    /// A database error.
    pub fn compact_revisions_step(
        &self,
        after: Option<&str>,
        limit: usize,
    ) -> Result<crate::history::CompactedRevisions> {
        let should_run = self.read(|connection| {
            crate::history::has_compactable(connection, crate::history::DEFAULT_KEEP_RECENT)
        })?;
        if !should_run {
            return Ok(crate::history::CompactedRevisions {
                compacted: 0,
                released_blobs: Vec::new(),
                next: None,
            });
        }
        let outcome = self.commit(|tx| {
            tx.set_producer("history.compact");
            crate::history::compact_step(
                tx,
                after,
                limit,
                crate::history::DEFAULT_KEEP_RECENT,
                crate::history::DEFAULT_KEYFRAME_STRIDE,
            )
        })?;
        Ok(outcome.value)
    }

    /// Run one bounded batch of keyframe revision compaction from the beginning.
    ///
    /// # Errors
    /// A database error.
    pub fn compact_revisions(&self, limit: usize) -> Result<crate::history::CompactedRevisions> {
        self.compact_revisions_step(None, limit)
    }

    fn executed(outcome: &crate::commands::CommandOutcome, what: &str) -> Result<()> {
        if outcome.status == CommandStatus::Executed {
            return Ok(());
        }
        Err(VaultError::Invariant {
            context: format!(
                "{what}: {}",
                outcome
                    .detail
                    .as_ref()
                    .or(outcome.reason.as_ref())
                    .map_or("", String::as_str)
            ),
        })
    }

    /// Write the next batch of what the index file is owed (a commit's rest, a label's members, a
    /// re-founded file's every entity), in transactions of its own; returns how many rows are still
    /// owed (counted up to a thousand). **Nothing is cleared that was not written**, and a kill
    /// between the two leaves it owed.
    ///
    /// A batch is about the call budget long ([`crate::index::OWED_BATCH`] entities), so the caller
    /// holds the vault for it and no more. Does nothing inside a commit or a read.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn reindex_owed(&self) -> Result<usize> {
        if self.in_commit() {
            return Ok(0);
        }
        let connection = self.connection();
        crate::index::drain_batch(&connection, crate::index::OWED_BATCH, self.clock().now_ms())
    }

    /// Throw the index file's contents away and write them again from the rows, to the end (what the
    /// tests compare the incremental index with; a launched app drains by [`Self::reindex_owed`]).
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn rebuild_index(&self) -> Result<()> {
        crate::index::rebuild(&self.connection(), self.clock().now_ms())
    }

    /// Move the repeating alerts whose firing has passed on to their next, and drop the one-off
    /// alerts that came due long ago; returns how many items were moved. The alerts are derived data
    /// in the index file, so this is a transaction on that file and no commit of the vault's. A
    /// caller about to read the next alerts runs this first. Does nothing inside a commit.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn advance_alerts(&self) -> Result<usize> {
        if self.in_commit() {
            return Ok(0);
        }
        let now = self.clock().now_ms();
        let connection = self.connection();
        crate::index::in_tx(&connection, |connection| {
            crate::alerts::advance(connection, now)
        })
    }

    /// Whether any search row is owed.
    ///
    /// # Errors
    /// SQLite's refusal.
    pub fn index_owed(&self) -> Result<bool> {
        self.read(|connection| Ok(crate::index::owed(connection)? > 0))
    }

    /// Look at the next `limit` files of the byte store after `after` (in hash
    /// order; `""` starts) and delete those that no `blob` row claims and that
    /// were written before `before`.
    ///
    /// **`limit` bounds the files looked at, not the files deleted**: a store of
    /// thousands of claimed files costs one batch each hundreds, and a caller
    /// holding the vault per batch never holds it for the whole store.
    ///
    /// # Errors
    /// The vault's read, or the store refusing to list or delete.
    pub fn sweep_unclaimed_files(
        &self,
        before: SystemTime,
        after: &str,
        limit: usize,
    ) -> Result<Swept> {
        let Some(store) = self.blobs() else {
            return Ok(Swept {
                removed: Vec::new(),
                next: None,
            });
        };
        let invariant = |what: &str, error: &dyn std::fmt::Display| VaultError::Invariant {
            context: format!("the byte store could not {what}: {error}"),
        };
        let mut removed = Vec::new();
        let mut looked = 0usize;
        let mut last = String::new();
        // THE DIRECTORY IS LISTED ONCE PER SWEEP (#1191, V20), by the batch that starts it
        // (`after` empty); the batches after it resume from the listing by name. Listing the
        // library again for every batch made a sweep quadratic in the library.
        let mut index = {
            let mut listing = self.sweep_listing.borrow_mut();
            if after.is_empty() || listing.is_none() {
                *listing = Some(
                    store
                        .ids()
                        .map_err(|e| invariant("list its files", &e))?
                        .into_iter()
                        .collect(),
                );
            }
            listing
                .as_ref()
                .map_or(0, |ids| ids.partition_point(|id| id.as_str() <= after))
        };
        loop {
            let Some(id) = self
                .sweep_listing
                .borrow()
                .as_ref()
                .and_then(|ids| ids.get(index).cloned())
            else {
                break;
            };
            if looked >= limit {
                return Ok(Swept {
                    removed,
                    next: Some(last),
                });
            }
            index += 1;
            looked += 1;
            last.clone_from(&id);
            let Ok(Some(path)) = store.path_of(&id) else {
                continue;
            };
            let Ok(written) = std::fs::metadata(&path).and_then(|m| m.modified()) else {
                continue;
            };
            if written >= before {
                continue;
            }
            // One primary-key lookup per old file, not a read of the whole table.
            let claimed: bool = match crate::blob::decode_hash(&id) {
                Some(bytes) => self.read(|connection| {
                    Ok(connection.query_row(
                        "SELECT EXISTS (SELECT 1 FROM blob WHERE hash = ?1)",
                        [bytes.as_slice()],
                        |row| row.get(0),
                    )?)
                })?,
                None => false,
            };
            if !claimed
                && store
                    .remove(&id)
                    .map_err(|e| invariant("delete a file", &e))?
            {
                removed.push(id);
            }
        }
        // The pass is done: the listing is not kept.
        *self.sweep_listing.borrow_mut() = None;
        Ok(Swept {
            removed,
            next: None,
        })
    }
}
