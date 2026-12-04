//! Read-only recovery mode, recoverable signed state journal, and catalog rebuild.
//!
//! When `state.db` is missing or blank while intact packfiles exist under `packs/`,
//! the gateway enters read-only recovery mode so `orphans_once`, `compact_packs_once`,
//! and `purge_once` can never delete unindexed packs. Signed heads, claims, and
//! retention holds are mirrored beside each vault's packfiles in `state.journal`
//! (NDJSON) so `rebuild_catalog` can reconstruct `state.db` from pack headers and
//! verified signatures alone.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::rules::ids::{Digest, GatewayId, Name, Nonce, Signature, TokenHash, VaultId};
use crate::rules::signing::{HeadFields, verify_claim, verify_head};
use crate::rules::state::{
    ClaimRecord, Fault, HeadRecord, Hold, ObjectRecord, SnapshotRecord, State as _, StoreFault,
    VaultRecord,
};
use crate::server::Shared;
use crate::server::state::SqliteState;
use crate::server::store::{ObjectStore, PACKS_DIR, PackLocation, scan_pack_entries};

/// Per-vault durable sidecar holding verified signed heads, claims, and hold state.
pub const JOURNAL_FILE: &str = "state.journal";

const HASH_BUF_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum JournalEntry {
    Head {
        name: Name,
        prev: Option<Name>,
        taken_at_ms: i64,
        epoch: u64,
        generation: u64,
        writes: u64,
        set_at_ms: i64,
        signature: Signature,
    },
    Claim {
        epoch: u64,
        head_seen: Option<Name>,
        nonce: Nonce,
        token_hash: TokenHash,
        signature: Signature,
        claimed_at_ms: i64,
    },
    Hold {
        names: Vec<Name>,
        held_at_ms: i64,
        purge_after_ms: i64,
    },
    Unhold {
        names: Option<Vec<Name>>,
    },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RebuildReport {
    pub vaults: u64,
    pub packs_scanned: u64,
    pub objects_indexed: u64,
    pub objects_damaged: u64,
    pub heads_restored: u64,
    pub claims_restored: u64,
    pub holds_restored: u64,
}

fn journal_path(data_dir: &Path, vault: &VaultId) -> PathBuf {
    data_dir
        .join(PACKS_DIR)
        .join(vault.hex())
        .join(JOURNAL_FILE)
}

/// Append one durable entry to `packs/<vault>/state.journal` and `sync_all`.
///
/// # Errors
///
/// Returns a [`StoreFault`] if the journal file cannot be created, written, or synced.
pub fn append_journal(
    data_dir: &Path,
    vault: &VaultId,
    entry: &JournalEntry,
) -> Result<(), StoreFault> {
    let path = journal_path(data_dir, vault);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| StoreFault::new(e.to_string()))?;
    }
    let mut line = serde_json::to_string(entry).map_err(|e| StoreFault::new(e.to_string()))?;
    line.push('\n');
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| StoreFault::new(e.to_string()))?;
    file.write_all(line.as_bytes())
        .map_err(|e| StoreFault::new(e.to_string()))?;
    file.sync_all()
        .map_err(|e| StoreFault::new(e.to_string()))?;
    Ok(())
}

/// Detect whether `state.db` is missing or inconsistent with intact packfiles on disk.
///
/// Returns `Some(reason)` when the gateway must start in read-only recovery mode
/// with all cleanup sweeps disabled.
///
/// # Errors
///
/// A [`StoreFault`] if `packs/` or `state.db` cannot be inspected.
pub fn catalog_needs_recovery(
    data_dir: &Path,
    state_existed: bool,
    state: &SqliteState,
    store: &ObjectStore,
) -> Result<Option<String>, StoreFault> {
    let packs = store
        .pack_files()
        .map_err(|e| StoreFault::new(e.to_string()))?;
    if packs.is_empty() {
        return Ok(None);
    }
    if !state_existed {
        return Ok(Some(format!(
            "state.db was missing while {} intact packfile(s) exist under packs/; started in read-only recovery mode with cleanup disabled. Run `centraid-gateway rebuild-catalog` to rebuild the catalog.",
            packs.len()
        )));
    }
    let mut by_vault: BTreeMap<VaultId, Vec<_>> = BTreeMap::new();
    for pack in packs {
        by_vault.entry(pack.vault).or_default().push(pack);
    }
    for (vault, vault_packs) in by_vault {
        let Some(vault_rec) = state.vault(&vault)? else {
            return Ok(Some(format!(
                "state.db has no vault record for {} despite {} intact packfile(s) under packs/; started in read-only recovery mode with cleanup disabled. Run `centraid-gateway rebuild-catalog` to rebuild the catalog.",
                &vault.hex()[..8],
                vault_packs.len()
            )));
        };
        let head = state.head(&vault)?;
        let mut unindexed = 0usize;
        for pack in &vault_packs {
            if !state.pack_has_objects(&vault, &pack.pack_id)?
                && !fully_duplicated(state, store, &vault, &pack.pack_id)?
            {
                unindexed += 1;
            }
        }
        let journal = match read_journal(data_dir, &vault) {
            Ok(journal) => journal,
            Err(error) => {
                return Ok(Some(format!(
                    "Cannot reconcile the recovery journal: {error}. Cleanup is disabled."
                )));
            }
        };
        let journal_ahead = journal.iter().any(|entry| match entry {
            JournalEntry::Head {
                epoch,
                generation,
                name,
                ..
            } => head.is_none_or(|head| {
                (*epoch, *generation) > (head.epoch, head.generation)
                    || ((*epoch, *generation) == (head.epoch, head.generation)
                        && *name != head.name)
            }),
            JournalEntry::Claim { epoch, .. } => *epoch > vault_rec.writer_epoch,
            _ => false,
        });
        if unindexed > 0 || journal_ahead || has_cancelled_hold(state, &vault, &journal)? {
            return Ok(Some(format!(
                "state.db disagrees with the journal or pack inventory of vault {} ({unindexed} unindexed packs). Cleanup is disabled. Run `centraid-gateway rebuild-catalog`.",
                &vault.hex()[..8]
            )));
        }
    }
    Ok(None)
}

fn has_cancelled_hold(
    state: &SqliteState,
    vault: &VaultId,
    journal: &[JournalEntry],
) -> Result<bool, StoreFault> {
    if !journal.iter().any(|entry| {
        matches!(
            entry,
            JournalEntry::Unhold { .. } | JournalEntry::Claim { .. }
        )
    }) {
        return Ok(false);
    }
    let mut holds = BTreeMap::new();
    let mut cleared = false;
    for entry in journal {
        match entry {
            JournalEntry::Hold { names, .. } => {
                holds.extend(names.iter().map(|name| (*name, true)))
            }
            JournalEntry::Unhold { names: Some(names) } => {
                holds.extend(names.iter().map(|name| (*name, false)))
            }
            JournalEntry::Unhold { names: None } | JournalEntry::Claim { .. } => {
                holds.clear();
                cleared = true;
            }
            JournalEntry::Head { .. } => {}
        }
    }
    let mut after = None;
    loop {
        let batch = state.held_objects(vault, after.as_ref(), 256)?;
        let Some(last) = batch.last() else {
            return Ok(false);
        };
        after = Some(last.name);
        if batch
            .iter()
            .any(|record| !holds.get(&record.name).copied().unwrap_or(!cleared))
        {
            return Ok(true);
        }
    }
}

fn fully_duplicated(
    state: &SqliteState,
    store: &ObjectStore,
    vault: &VaultId,
    pack: &crate::server::store::PackId,
) -> Result<bool, StoreFault> {
    let disk = |err: std::io::Error| StoreFault::new(err.to_string());
    let source = std::fs::File::open(store.pack_path(vault, pack)).map_err(disk)?;
    for (name, digest, _, len) in scan_pack_entries(&source).map_err(disk)? {
        let Some((record, other)) = state.object_with_location(vault, &name)? else {
            return Ok(false);
        };
        if record.digest != digest || record.size != len || record.damaged_at_ms.is_some() {
            return Ok(false);
        }
        let Ok(copy) = std::fs::File::open(store.pack_path(vault, &other.pack_id)) else {
            return Ok(false);
        };
        if !verify_pack_entry_digest(&copy, other.pack_offset, len, &digest).unwrap_or(false) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn verify_pack_entry_digest(
    file: &std::fs::File,
    offset: u64,
    len: u64,
    expected: &Digest,
) -> std::io::Result<bool> {
    let mut hasher = blake3::Hasher::new();
    let mut remaining = len;
    let mut pos = offset;
    let mut buf = [0_u8; HASH_BUF_BYTES];
    while remaining > 0 {
        let take = usize::try_from(remaining.min(buf.len() as u64)).unwrap_or(buf.len());
        ObjectStore::read_at(file, pos, &mut buf[..take])?;
        hasher.update(&buf[..take]);
        pos = pos.saturating_add(take as u64);
        remaining -= take as u64;
    }
    Ok(hasher.finalize().as_bytes() == expected.as_bytes())
}

fn read_journal(data_dir: &Path, vault: &VaultId) -> Result<Vec<JournalEntry>, StoreFault> {
    let path = journal_path(data_dir, vault);
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let content = std::fs::read_to_string(&path).map_err(|e| StoreFault::new(e.to_string()))?;
    let mut entries = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        entries.push(
            serde_json::from_str(trimmed)
                .map_err(|e| StoreFault::new(format!("invalid catalog journal: {e}")))?,
        );
    }
    Ok(entries)
}

/// Rebuild `state.db` from physical `.pack` headers and verified `state.journal` records,
/// exiting read-only recovery mode once committed.
///
/// # Errors
///
/// Returns [`Fault`] on I/O or database failure.
pub fn rebuild_catalog(shared: &Shared) -> Result<RebuildReport, Fault> {
    let now_ms = shared.now();
    let gateway_id: GatewayId = shared.identity().gateway_id();
    let store = shared.store();
    let packs = store
        .pack_files()
        .map_err(|e| StoreFault::new(e.to_string()))?;

    let mut by_vault: BTreeMap<VaultId, Vec<_>> = BTreeMap::new();
    for pack in packs {
        by_vault.entry(pack.vault).or_default().push(pack);
    }

    let mut report = RebuildReport::default();

    for (vault, vault_packs) in by_vault {
        report.vaults += 1;
        let mut scanned_objects: Vec<(Name, Digest, u64, PackLocation, bool)> = Vec::new();
        for pack in &vault_packs {
            let file = std::fs::File::open(store.pack_path(&vault, &pack.pack_id))
                .map_err(|e| StoreFault::new(e.to_string()))?;
            let entries = scan_pack_entries(&file)
                .map_err(|e| StoreFault::new(format!("scanning pack {}: {e}", pack.pack_id)))?;
            report.packs_scanned += 1;
            for (name, digest, payload_offset, len) in entries {
                let intact = verify_pack_entry_digest(&file, payload_offset, len, &digest)
                    .map_err(|e| StoreFault::new(e.to_string()))?;
                scanned_objects.push((
                    name,
                    digest,
                    len,
                    PackLocation {
                        pack_id: pack.pack_id,
                        pack_offset: payload_offset,
                    },
                    intact,
                ));
            }
        }

        let journal = read_journal(shared.data_dir(), &vault)?;
        let mut verified_heads: Vec<HeadRecord> = Vec::new();
        let mut verified_claim: Option<ClaimRecord> = None;
        let mut active_holds: BTreeMap<Name, (i64, i64)> = BTreeMap::new();

        for entry in journal {
            match entry {
                JournalEntry::Head {
                    name,
                    prev,
                    taken_at_ms,
                    epoch,
                    generation,
                    writes,
                    set_at_ms,
                    signature,
                } => {
                    let fields = HeadFields {
                        epoch,
                        generation,
                        writes,
                        taken_at_ms,
                        manifest: name,
                        prev,
                    };
                    if verify_head(&gateway_id, &vault, &fields, &signature) {
                        verified_heads.push(HeadRecord {
                            name,
                            prev,
                            taken_at_ms,
                            epoch,
                            generation,
                            writes,
                            set_at_ms,
                            signature,
                        });
                    }
                }
                JournalEntry::Claim {
                    epoch,
                    head_seen,
                    nonce,
                    token_hash,
                    signature,
                    claimed_at_ms,
                } => {
                    if verify_claim(
                        &gateway_id,
                        &vault,
                        epoch,
                        head_seen.as_ref(),
                        &nonce,
                        &token_hash,
                        &signature,
                    ) {
                        let replace = verified_claim.as_ref().is_none_or(|cur| epoch >= cur.epoch);
                        if replace {
                            verified_claim = Some(ClaimRecord {
                                vault,
                                epoch,
                                head_seen,
                                nonce,
                                token_hash,
                                signature,
                                claimed_at_ms,
                            });
                            active_holds.clear();
                        }
                    }
                }
                JournalEntry::Hold {
                    names,
                    held_at_ms,
                    purge_after_ms,
                } => {
                    for name in names {
                        active_holds.insert(name, (held_at_ms, purge_after_ms));
                    }
                }
                JournalEntry::Unhold { names } => match names {
                    Some(list) => {
                        for name in list {
                            active_holds.remove(&name);
                        }
                    }
                    None => active_holds.clear(),
                },
            }
        }

        shared.rules(|gateway| {
            gateway.state.atomically(|state| {
                let mut vault_rec = state
                    .vault(&vault)?
                    .unwrap_or_else(|| VaultRecord::founded(vault, now_ms));

                if let Some(claim) = &verified_claim
                    && claim.epoch >= vault_rec.writer_epoch
                {
                    vault_rec.writer_epoch = claim.epoch;
                    vault_rec.moved_at_ms = Some(claim.claimed_at_ms);
                }

                let latest_head = verified_heads
                    .iter()
                    .max_by_key(|h| (h.epoch, h.generation, h.writes, h.set_at_ms))
                    .copied();
                if let Some(head) = latest_head
                    && !scanned_objects
                        .iter()
                        .any(|(name, _, _, _, intact)| *name == head.name && *intact)
                {
                    return Err(StoreFault::new("the signed head has no intact manifest").into());
                }
                if let Some(head) = latest_head
                    && head.epoch >= vault_rec.writer_epoch
                {
                    vault_rec.writer_epoch = head.epoch;
                    vault_rec.generation = vault_rec.generation.max(head.generation);
                    vault_rec.writes = vault_rec.writes.max(head.writes);
                }

                state.put_vault(&vault_rec)?;
                crate::rules::engine::invalidate_catalog(state, &vault, b"catalog rebuild")?;

                let mut present_names = std::collections::BTreeSet::new();
                let mut verified_names = std::collections::BTreeSet::new();
                for (name, digest, size, loc, intact) in &scanned_objects {
                    let first = present_names.insert(*name);
                    if !first && (!*intact || verified_names.contains(name)) {
                        continue;
                    }
                    if *intact {
                        verified_names.insert(*name);
                    }
                    let hold = active_holds.get(name).map(|(at_ms, purge_after_ms)| Hold {
                        at_ms: *at_ms,
                        purge_after_ms: *purge_after_ms,
                    });
                    state.stage_pack_location(*loc)?;
                    state.put_object(
                        &vault,
                        &ObjectRecord {
                            name: *name,
                            digest: *digest,
                            size: *size,
                            created_at_ms: now_ms,
                            hold,
                            damaged_at_ms: (!*intact).then_some(now_ms),
                        },
                    )?;
                    report.objects_indexed += 1;
                    if !*intact {
                        report.objects_damaged += 1;
                    }
                    if hold.is_some() {
                        report.holds_restored += 1;
                    }
                }

                if let Some(claim) = &verified_claim {
                    state.put_claim(claim)?;
                    report.claims_restored += 1;
                }

                for head in &verified_heads {
                    if !present_names.contains(&head.name) {
                        continue;
                    }
                    let hold = active_holds
                        .get(&head.name)
                        .map(|(at_ms, purge_after_ms)| Hold {
                            at_ms: *at_ms,
                            purge_after_ms: *purge_after_ms,
                        });
                    state.put_snapshot(
                        &vault,
                        &SnapshotRecord {
                            name: head.name,
                            taken_at_ms: head.taken_at_ms,
                            registered_at_ms: head.set_at_ms,
                            epoch: head.epoch,
                            generation: head.generation,
                            writes: head.writes,
                            prev: head.prev,
                            signature: head.signature,
                            hold,
                        },
                    )?;
                }

                if let Some(head) = latest_head
                    && present_names.contains(&head.name)
                {
                    state.put_head(&vault, &head)?;
                    report.heads_restored += 1;
                }

                Ok(())
            })
        })?;
    }

    shared.clear_recovery_mode();
    Ok(report)
}
