//! THE VAULT HERE GIVES WAY TO THE RESTORED ONE (#1301, owner ruling 2026-12-24).
//!
//! One vault is on the phone and nothing switches it, so a restored vault that is not the one in
//! front takes its place, and the one it replaces is removed. The order is what keeps a member's
//! rows: [`Shelf::make_room`] judges the vault here again right before the claim and notes on disk
//! what is being brought back; [`Shelf::step_aside`] runs only once the new vault is open, and
//! commits with one write of [`Journal`]. Before that write a launch throws the new copy away and
//! opens the vault here; after it a launch finishes the removal. The keys of a vault that left are
//! the shell's, so [`Shelf::leaving_ops`] says what is still to be deleted until the stores confirm
//! it.

use centraid_core::rooms::RoomCtx as _;
use centraid_domain::apps::entity;
use centraid_domain::read::Args;
use centraid_domain::read::door::run_on;
use centraid_vault::backup::state::DeviceState;

use super::{
    Handle, Holding, Inner, Path, PathBuf, Shelf, VaultError, VaultKey, VaultSecrets, files,
    identify, shut, strings, wire,
};
use crate::backup::line::device_name;
use crate::backup::reading::{Destination, Reading};
use crate::strings::Locale;

const JOURNAL_FILE: &str = "shelf.replacing";

#[derive(Default)]
struct Journal {
    bringing: Option<Bringing>,
    leaving: Vec<Leaving>,
}

#[derive(Clone)]
struct Bringing {
    home: String,
    fresh: bool,
    front: String,
}

#[derive(Clone)]
pub(super) struct Leaving {
    home: String,
    vault_id: String,
    identity: Option<String>,
    index: Option<u32>,
    own: Option<String>,
    member_key: bool,
    key_shared: bool,
    front: String,
}

pub(super) struct Room {
    bringing: Bringing,
    agreed: bool,
}

pub(super) struct Aside {
    vault_id: String,
    standing: Standing,
    writes: Option<u64>,
    /// The synchronised copy of its key stays: another phone may have taken the vault without this
    /// one having heard, and would lose the key with it. Only a vault never used takes its own along.
    key_shared: bool,
}

enum Standing {
    Unused,
    Damaged,
    Held(Box<wire::VaultHere>),
}

struct InFront {
    vault_id: String,
    name: String,
    home: Option<String>,
    key: Option<VaultKey>,
    keyed: bool,
    core: Option<Handle>,
}

impl Journal {
    fn read(dir: &Path) -> Self {
        std::fs::read(dir.join(JOURNAL_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .map(|value| Self::parse(&value))
            .unwrap_or_default()
    }

    fn parse(value: &serde_json::Value) -> Self {
        let text = |value: &serde_json::Value, key: &str| {
            value.get(key).and_then(|v| v.as_str()).map(str::to_owned)
        };
        let bringing = value.get("bringing").and_then(|one| {
            Some(Bringing {
                home: text(one, "home")?,
                fresh: one.get("fresh")?.as_bool()?,
                front: text(one, "front")?,
            })
        });
        let leaving = value
            .get("leaving")
            .and_then(|all| all.as_array())
            .into_iter()
            .flatten()
            .filter_map(|one| {
                Some(Leaving {
                    home: text(one, "home")?,
                    vault_id: text(one, "vault_id")?,
                    identity: text(one, "identity"),
                    index: one
                        .get("index")
                        .and_then(serde_json::Value::as_u64)
                        .and_then(|index| u32::try_from(index).ok()),
                    own: text(one, "own"),
                    member_key: one.get("member_key")?.as_bool()?,
                    key_shared: one.get("key_shared")?.as_bool()?,
                    front: text(one, "front")?,
                })
            })
            .collect();
        Self { bringing, leaving }
    }

    fn write(&self, dir: &Path) -> std::io::Result<()> {
        use std::io::Write as _;
        let target = dir.join(JOURNAL_FILE);
        if self.bringing.is_none() && self.leaving.is_empty() {
            match std::fs::remove_file(&target) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
                _ => return std::fs::File::open(dir)?.sync_all(),
            }
        }
        let value = serde_json::json!({
            "bringing": self.bringing.as_ref().map(|one| serde_json::json!({
                "home": one.home, "fresh": one.fresh, "front": one.front,
            })),
            "leaving": self.leaving.iter().map(|one| serde_json::json!({
                "home": one.home, "vault_id": one.vault_id, "identity": one.identity,
                "index": one.index, "own": one.own, "member_key": one.member_key,
                "key_shared": one.key_shared, "front": one.front,
            })).collect::<Vec<_>>(),
        });
        let temp = dir.join(format!(".{JOURNAL_FILE}.{}.tmp", std::process::id()));
        let written = std::fs::File::create(&temp).and_then(|mut file| {
            file.write_all(value.to_string().as_bytes())?;
            file.sync_all()
        });
        written
            .and_then(|()| std::fs::rename(&temp, &target))
            .inspect_err(|_| {
                let _ = std::fs::remove_file(&temp);
            })?;
        std::fs::File::open(dir)?.sync_all()
    }
}

fn dir_name(home: &Path) -> Option<String> {
    Some(home.file_name()?.to_str()?.to_owned())
}

fn stops(here: &wire::VaultHere) -> bool {
    here.stop != wire::vault_here::Stop::Unspecified as i32
}

fn unreadable<E: std::fmt::Display>(error: E) -> centraid_core::CoreError {
    centraid_core::CoreError::InvalidRequest {
        detail: error.to_string(),
    }
}

fn writes_of(core: &Handle) -> Option<u64> {
    core.with_vault(|vault| {
        Ok(vault
            .read(centraid_vault::clock::writes_and_written_at)
            .map(|(writes, _)| u64::try_from(writes).ok())?)
    })
    .ok()
    .flatten()
}

fn unused(core: &Handle) -> bool {
    let setting_up = core.device().is_ok_and(|store| {
        store
            .get(crate::room::setup::ASKED)
            .is_ok_and(|asked| asked.as_deref() == Some(crate::room::setup::UNDER_WAY))
    });
    core.with_vault(|vault| {
        let started = centraid_vault::first_item::read_first_item_at(vault)?.is_some();
        let own = vault
            .read(|connection| {
                Ok::<_, VaultError>(run_on(connection, &entity::HAS_OWN_ITEM, &Args::new()))
            })?
            .map_err(unreadable)?;
        Ok(own.rows == [false] && (setting_up || !started))
    })
    .unwrap_or(false)
}

fn held(core: &Handle) -> Vec<wire::HeldCount> {
    core.with_vault(|vault| {
        let (shown, other) = vault.read(|connection| {
            Ok((
                run_on(connection, &entity::LIVE_COUNTS_BY_KIND, &Args::new()),
                run_on(connection, &entity::OTHER_LIVE_COUNTS_BY_KIND, &Args::new()),
            ))
        })?;
        let mut rows = shown.map_err(unreadable)?.rows;
        rows.extend(other.map_err(unreadable)?.rows);
        rows.sort_unstable_by(|a, b| a.kind.cmp(&b.kind));
        Ok(rows)
    })
    .map(|rows| {
        rows.into_iter()
            .filter_map(|row| {
                Some(wire::HeldCount {
                    kind: row.kind,
                    count: u64::try_from(row.count).ok()?,
                })
            })
            .collect()
    })
    .unwrap_or_default()
}

fn reading(core: &Handle) -> Option<Reading> {
    let asked = wire::Request {
        kind: Some(wire::request::Kind::BackupStatus(
            wire::BackupStatusRequest {},
        )),
    };
    match core.call(&asked).ok()?.kind? {
        wire::response::Kind::BackupStatus(status) => Some(Reading::from_wire(&status)),
        _ => None,
    }
}

const fn holds_what_was_sent(gateway: &Destination) -> bool {
    gateway.last_ack_ms.is_some()
        && !(gateway.pair_again
            || gateway.rolled_back
            || gateway.newest_damaged
            || gateway.damage_found
            || gateway.unreadable_backup
            || gateway.reach == wire::WaitReason::PairAgain as i32)
}

fn waits(reading: &Reading, gateway: &Destination) -> bool {
    gateway.records_behind || gateway.behind_files > 0 || reading.discovery_pending > 0
}

fn waiting(core: &Handle, reading: &Reading, gateway: &Destination) -> Option<u64> {
    if !holds_what_was_sent(gateway) {
        return None;
    }
    let files = reading
        .class(wire::BackupClass::Originals)
        .map_or(0, |class| class.owed)
        .saturating_add(reading.discovery_pending)
        .saturating_add(reading.left_out_items);
    let files_wait =
        gateway.behind_files > 0 || reading.discovery_pending > 0 || reading.left_out_items > 0;
    let items = match (gateway.records_behind, files_wait) {
        (true, false) => {
            let state = DeviceState::open_beside(core.path()).ok()?;
            let acknowledged = state.paired_gateway().ok()??.acked_writes;
            state
                .items_changed_since(acknowledged, writes_of(core)?)
                .ok()??
        }
        (false, true) => files,
        _ => return None,
    };
    (items > 0).then_some(items)
}

impl Shelf {
    fn in_front(&self) -> Option<InFront> {
        let mut inner = self.lock();
        let id = inner.foreground.clone()?;
        let core = self.wake_locked(&mut inner, &id);
        let held = inner.holdings.iter().find(|held| held.vault_id == id)?;
        Some(InFront {
            home: held.path.parent().and_then(dir_name),
            name: held.name.clone(),
            key: held
                .key
                .clone()
                .or_else(|| self.secrets.vault_key(&held.vault_id)),
            keyed: held.keyed,
            vault_id: id,
            core,
        })
    }

    fn judge(&self, front: &InFront) -> Standing {
        let Some(core) = &front.core else {
            return Standing::Damaged;
        };
        let sample = self.dev_seed().is_some_and(|seed| {
            front.key.as_ref().is_some_and(|key| {
                key.own.is_none()
                    && self.secrets.seed_for(key).as_deref()
                        == Some(seed.trim().to_ascii_lowercase().as_str())
            })
        });
        if sample || unused(core) {
            return Standing::Unused;
        }
        let mut here = wire::VaultHere {
            vault_id: front.vault_id.clone(),
            name: Some(front.name.trim())
                .filter(|name| *name != strings::vault::default_vault_name(Locale::En))
                .unwrap_or_default()
                .to_owned(),
            held: held(core),
            stop: wire::vault_here::Stop::Unsent as i32,
            ..Default::default()
        };
        let Some(reading) = reading(core) else {
            return Standing::Held(Box::new(here));
        };
        let Some(gateway) = reading.destinations.first() else {
            here.stop = wire::vault_here::Stop::NoBackup as i32;
            here.device = reading
                .forgotten
                .map(|(label, _)| label)
                .unwrap_or_default();
            return Standing::Held(Box::new(here));
        };
        here.device = device_name(Locale::En, gateway);
        here.read_only = reading.frozen;
        let own = front.key.as_ref().and_then(|key| key.own.as_deref());
        if !front.keyed || !holds_what_was_sent(gateway) || waits(&reading, gateway) {
            here.items = waiting(core, &reading, gateway).filter(|_| front.keyed);
        } else if reading.left_out_items > 0 {
            here.items = Some(reading.left_out_items);
            here.left_out = true;
        } else if !self.secrets.saved_for(own) {
            here.stop = wire::vault_here::Stop::KeyNotSaved as i32;
        } else {
            here.stop = wire::vault_here::Stop::Unspecified as i32;
        }
        Standing::Held(Box::new(here))
    }

    /// The vault in front and how it stands, unless a restore into one of `homes` is a restore of it.
    fn other_than(&self, homes: &[PathBuf]) -> Option<(InFront, Standing)> {
        let front = self.in_front()?;
        let derived = front.key.as_ref().and_then(|key| self.home_name(key));
        if homes
            .iter()
            .filter_map(|home| dir_name(home))
            .any(|home| Some(&home) == front.home.as_ref() || Some(&home) == derived.as_ref())
        {
            return None;
        }
        let standing = self.judge(&front);
        Some((front, standing))
    }

    pub(super) fn here(&self, homes: &[PathBuf]) -> Option<wire::VaultHere> {
        match self.other_than(homes)?.1 {
            Standing::Held(here) => Some(*here),
            Standing::Unused | Standing::Damaged => None,
        }
    }

    pub(super) fn room_for(
        &self,
        home: &Path,
        agreed: &str,
    ) -> centraid_core::Result<Option<wire::VaultHere>> {
        let Some((front, standing)) = self.other_than(&[home.to_path_buf()]) else {
            return Ok(None);
        };
        let agreed = match standing {
            Standing::Held(here) if stops(&here) || here.vault_id != agreed => {
                return Ok(Some(*here));
            }
            Standing::Held(_) => true,
            Standing::Unused | Standing::Damaged => false,
        };
        let name = dir_name(home).ok_or_else(|| unreadable("a vault directory has no name"))?;
        let mut inner = self.lock();
        if inner.foreground.as_ref() != Some(&front.vault_id) {
            return Err(unreadable("the vault in front changed"));
        }
        if let Some(stale) = inner.room.take_if(|room| room.bringing.home != name) {
            self.give_up(&mut inner, &stale);
        }
        let bringing = Bringing {
            fresh: inner.room.as_ref().map_or_else(
                || !home.join(files::VAULT_FILE).exists(),
                |room| room.bringing.fresh,
            ),
            home: name,
            front: front.vault_id,
        };
        self.journal(&inner, Some(&bringing)).map_err(unreadable)?;
        inner.room = Some(Room { bringing, agreed });
        Ok(None)
    }

    /// Give up the restore into `home`, or whichever is under way: what it laid down goes. Answers
    /// whether one was.
    pub(super) fn take_back_room(&self, home: Option<&Path>) -> bool {
        let named = home.and_then(dir_name);
        let mut inner = self.lock();
        let Some(room) = inner
            .room
            .take_if(|room| named.is_none() || named.as_ref() == Some(&room.bringing.home))
        else {
            return false;
        };
        self.give_up(&mut inner, &room);
        true
    }

    fn give_up(&self, inner: &mut Inner, room: &Room) {
        let Some(front) = self.front.get() else {
            return;
        };
        if room.bringing.fresh {
            let file = front
                .dir()
                .join(&room.bringing.home)
                .join(files::VAULT_FILE);
            if let Some(at) = inner.holdings.iter().position(|held| held.path == file) {
                let going = inner.holdings.remove(at);
                if let Some(core) = &going.core {
                    shut(core);
                }
            }
            files::delete_vault(front.dir(), &file);
        }
        if let Err(error) = self.journal(inner, None) {
            tracing::warn!(%error, "the shelf's note of a restore stays; the next launch takes it");
        }
    }

    fn journal(&self, inner: &Inner, bringing: Option<&Bringing>) -> std::io::Result<()> {
        let front = (self.front.get()).ok_or(std::io::ErrorKind::NotConnected)?;
        Journal {
            bringing: bringing.cloned(),
            leaving: inner.leaving.clone(),
        }
        .write(front.dir())
    }

    /// Finish at launch what a process that died was in the middle of. Answers the directories no
    /// vault may be opened from.
    pub(super) fn settle_journal(&self, inner: &mut Inner) -> Vec<String> {
        let Some(front) = self.front.get() else {
            return Vec::new();
        };
        let dir = front.dir();
        let mut journal = Journal::read(dir);
        let mut skipped = Vec::new();
        if let Some(bringing) = journal.bringing.take() {
            files::write_foreground(dir, Some(&bringing.front));
            let home = dir.join(&bringing.home);
            if bringing.fresh && home.exists() && {
                files::delete_vault(dir, &home.join(files::VAULT_FILE));
                home.exists()
            } {
                skipped.push(bringing.home.clone());
                journal.bringing = Some(bringing);
            }
        }
        for gone in &journal.leaving {
            if files::read_foreground(dir).as_ref() == Some(&gone.vault_id) {
                files::write_foreground(dir, Some(&gone.front));
            }
            let home = dir.join(&gone.home);
            files::delete_vault(dir, &home.join(files::VAULT_FILE));
            if home.exists() {
                skipped.push(gone.home.clone());
            }
        }
        inner.leaving.clone_from(&journal.leaving);
        if let Err(error) = journal.write(dir) {
            tracing::warn!(%error, "the shelf's note of a restore stays; the next launch takes it");
        }
        skipped
    }

    /// How the vault in front stands now, before the shelf is locked to replace it.
    pub(super) fn aside(&self) -> Option<Aside> {
        let front = self.in_front()?;
        let writes = front.core.as_ref().and_then(writes_of);
        let standing = self.judge(&front);
        Some(Aside {
            key_shared: !matches!(standing, Standing::Unused)
                || front
                    .core
                    .as_ref()
                    .and_then(reading)
                    .is_none_or(|backup| backup.frozen),
            standing,
            vault_id: front.vault_id,
            writes,
        })
    }

    pub(super) fn may_go(inner: &Inner, aside: &Aside) -> bool {
        inner.foreground.as_ref() == Some(&aside.vault_id)
            && match &aside.standing {
                Standing::Unused | Standing::Damaged => true,
                Standing::Held(here) => {
                    !stops(here)
                        && inner
                            .room
                            .as_ref()
                            .is_some_and(|room| room.agreed && room.bringing.front == here.vault_id)
                }
            }
    }

    /// `incoming` is open: put it in front, and remove the vault that was there unless it is a
    /// damaged one, which stays on the phone. An `Err` changed nothing: the vault that was in front
    /// still is. Either way the answer is the core to wake once the shelf is unlocked.
    pub(super) fn step_aside(
        &self,
        inner: &mut Inner,
        aside: &Aside,
        incoming: &str,
    ) -> Result<Option<Handle>, Option<Handle>> {
        let Some(front) = self.front.get() else {
            return Err(None);
        };
        let Some(at) = inner
            .holdings
            .iter()
            .position(|held| held.vault_id == aside.vault_id)
        else {
            return Err(None);
        };
        if matches!(aside.standing, Standing::Damaged) {
            let resume = self.set_foreground(inner, Some(incoming.to_owned()));
            if self.journal(inner, None).is_err() {
                return Err(self.set_foreground(inner, Some(aside.vault_id.clone())));
            }
            inner.room = None;
            return Ok(resume);
        }
        if let Some(core) = inner.holdings[at].core.take() {
            let _ = core.locker_lock();
            self.push_follow_boundary_effects(core.suspend_follow());
            shut(&core);
        }
        let path = inner.holdings[at].path.clone();
        let written = self.open(&path, false, None, false).and_then(|(probe, _)| {
            let written = writes_of(&probe).filter(|_| identify(&probe).is_some());
            shut(&probe);
            written
        });
        let leaving = self.leaving_of(&inner.holdings[at], incoming, aside.key_shared);
        inner.leaving.extend(leaving);
        files::write_foreground(front.dir(), Some(incoming));
        if written.is_none() || written != aside.writes || self.journal(inner, None).is_err() {
            inner.leaving.pop();
            files::write_foreground(front.dir(), Some(&aside.vault_id));
            return Err(self.wake_locked(inner, &aside.vault_id));
        }
        inner.room = None;
        inner.holdings.remove(at);
        files::delete_vault(front.dir(), &path);
        self.filling()
            .erased(self.secrets.identity_of(&aside.vault_id).as_deref());
        self.secrets.forget_identity(&aside.vault_id);
        Ok(self.set_foreground(inner, Some(incoming.to_owned())))
    }

    fn leaving_of(&self, held: &Holding, front: &str, key_shared: bool) -> Option<Leaving> {
        let key = held
            .key
            .clone()
            .or_else(|| self.secrets.vault_key(&held.vault_id));
        let own = self.secrets.own_seed_of(&held.vault_id);
        let only_one = self.secrets.any_vault_index() && self.secrets.next_vault_index() == 1;
        Some(Leaving {
            home: held.path.parent().and_then(dir_name)?,
            identity: self.secrets.identity_of(&held.vault_id),
            index: key.as_ref().map(|key| key.index),
            member_key: key.is_some_and(|key| key.own.is_none())
                && (self.secrets.words_saved() || (only_one && self.secrets.words().is_some())),
            vault_id: held.vault_id.clone(),
            own,
            key_shared,
            front: front.to_owned(),
        })
    }

    /// What the vaults that left still have in the phone's secret stores, one vault at a time.
    /// Empty when nothing is owed, and while a restore is under way.
    pub(crate) fn leaving_ops(&self) -> Vec<wire::SecretOp> {
        let Some(front) = self.front.get() else {
            return Vec::new();
        };
        let mut inner = self.lock();
        if !inner.loaded || inner.room.is_some() || !self.secrets.loaded() {
            return Vec::new();
        }
        while let Some(gone) = inner.leaving.first().cloned() {
            let home = front.dir().join(&gone.home);
            let back = inner
                .holdings
                .iter()
                .any(|held| held.vault_id == gone.vault_id);
            if !back {
                files::delete_vault(front.dir(), &home.join(files::VAULT_FILE));
                let owed: Vec<_> = self
                    .owed_by(&inner, &gone)
                    .into_iter()
                    .filter(|op| !self.secrets.confirms_op(op))
                    .collect();
                if !owed.is_empty() {
                    return owed;
                }
                if home.exists() {
                    return Vec::new();
                }
            }
            inner.leaving.remove(0);
            if let Err(error) = self.journal(&inner, None) {
                tracing::warn!(%error, "the shelf's note of a removed vault stays");
            }
        }
        Vec::new()
    }

    fn owed_by(&self, inner: &Inner, gone: &Leaving) -> Vec<wire::SecretOp> {
        let mut ops = vec![VaultSecrets::forget_vault_index(&gone.vault_id)];
        if let Some(own) = &gone.own {
            ops.push(VaultSecrets::unbind_own_vault(&gone.vault_id));
            let used = inner.holdings.iter().any(|held| {
                self.secrets.own_seed_of(&held.vault_id).as_ref() == Some(own)
                    || held.key.as_ref().and_then(|key| key.own.as_ref()) == Some(own)
            });
            if !used {
                ops.extend(if gone.key_shared {
                    self.secrets.forget_own_seed_here(own)
                } else {
                    self.secrets.forget_own_seed(own)
                });
            }
        }
        let kept: Vec<Option<String>> = inner
            .holdings
            .iter()
            .map(|held| self.secrets.identity_of(&held.vault_id))
            .collect();
        match &gone.identity {
            Some(identity) if kept.iter().any(|held| held.as_ref() == Some(identity)) => {}
            Some(identity) => ops.extend(self.secrets.forget_vault_tokens(identity)),
            None if inner.damaged || inner.unavailable => {}
            None => {
                if let Some(kept) = kept.into_iter().collect::<Option<Vec<_>>>() {
                    ops.extend(self.secrets.forget_tokens_outside(&kept));
                }
            }
        }
        if gone.member_key && self.nothing_opens_with_the_members_key(inner, gone) {
            ops.extend(if gone.key_shared {
                VaultSecrets::forget_seed_here()
            } else {
                VaultSecrets::forget_seed()
            });
        }
        ops
    }

    fn nothing_opens_with_the_members_key(&self, inner: &Inner, gone: &Leaving) -> bool {
        if inner.damaged || inner.unavailable {
            return false;
        }
        if inner.holdings.iter().any(|held| {
            held.key.as_ref().is_none_or(|key| key.own.is_none())
                && self.secrets.own_seed_of(&held.vault_id).is_none()
        }) {
            return false;
        }
        if self.secrets.seed().is_none() {
            return true;
        }
        gone.identity.is_some() && gone.index.and_then(|at| self.identity_at(at)) == gone.identity
    }

    fn identity_at(&self, index: u32) -> Option<String> {
        centraid_core::phone::Keyring::derive(&self.seed_of(&VaultKey { index, own: None })?, index)
            .ok()
            .map(|keyring| keyring.vault_hex())
    }
}
