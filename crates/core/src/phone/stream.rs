use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::sync::{Arc, Weak};

use centraid_gateway::client::SelectedPath;
use centraid_gateway::rules::ids::Token;
use centraid_media::sealed::{Class, Digest, Name, Ref};
use centraid_vault::backup::staging::Staging;
use centraid_vault::backup::state::Gateway;
use centraid_vault::backup::store::{Outgoing, Store};

use super::drive::Conditions;
use super::link::GatewayStore;
use crate::handle::HandleState;
use crate::stage::OsChunks;

const GROUP_BYTES: u64 = 8 * 1024 * 1024;
const GROUP_ITEMS: usize = 32;

pub(crate) enum Outcome {
    Stage(Outgoing),
    Sent,
    Failed(Vec<Outgoing>),
}

struct Queued {
    reference: Ref,
    video: bool,
}

pub(crate) struct Upload {
    owner: Weak<HandleState>,
    store: Arc<GatewayStore>,
    video: bool,
}

pub(super) struct Connection {
    destination: Gateway,
    token: Token,
    waiting: BTreeMap<Name, Queued>,
    store: Arc<GatewayStore>,
}

impl std::fmt::Debug for Connection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Connection").finish_non_exhaustive()
    }
}

fn same_route(a: &Gateway, b: &Gateway) -> bool {
    a.gateway_id == b.gateway_id
        && a.epoch == b.epoch
        && a.addrs == b.addrs
        && a.relay_url == b.relay_url
        && a.relay_custom == b.relay_custom
}

fn video(media_type: &str) -> bool {
    !media_type.trim().to_ascii_lowercase().starts_with("image/")
}

fn permits(handle: &HandleState, video: bool) -> bool {
    let conditions = Conditions::remembered(handle.plane(), false);
    !conditions.metered && conditions.admits(Class::Originals, video)
}

pub(crate) fn open(
    owner: Weak<HandleState>,
    media_type: &str,
    destinations: &[Gateway],
) -> Option<Upload> {
    let handle = owner.upgrade()?;
    let video = video(media_type);
    if !permits(&handle, video) {
        return None;
    }
    let plane = handle.plane();
    let [destination] = destinations else {
        return None;
    };
    if destination.moved_epoch.is_some() || destination.claim_owed || destination.conf.is_none() {
        return None;
    }
    let token = *plane.tokens().get(&destination.gateway_id)?;
    let mut cache = plane.stream.lock().ok()?;
    if cache
        .as_ref()
        .is_none_or(|c| !same_route(&c.destination, destination) || c.token != token)
    {
        let store = GatewayStore::for_gateway(
            destination,
            token,
            handle.keyring().ok()?.vault.identity.signing(),
            &handle.runtime_handle().ok()?,
        )
        .ok()?;
        *cache = Some(Connection {
            destination: destination.clone(),
            waiting: BTreeMap::new(),
            token,
            store: Arc::new(store),
        });
    }
    Some(Upload {
        owner,
        store: Arc::clone(&cache.as_ref()?.store),
        video,
    })
}

pub(crate) fn queued(plane: &super::Plane, media_type: &str, sealed: &OsChunks) {
    let Ok(mut cache) = plane.stream.lock() else {
        return;
    };
    let Some(c) = cache.as_mut() else { return };
    if let [reference] = sealed.refs.as_slice()
        && c.waiting.len() < GROUP_ITEMS - 1
        && c.waiting_bytes() + u64::from(reference.len) < GROUP_BYTES
    {
        c.waiting.insert(
            reference.name,
            Queued {
                reference: *reference,
                video: video(media_type),
            },
        );
    }
}

impl Upload {
    fn allowed(&self, handle: &HandleState, video: bool) -> Option<bool> {
        if !permits(handle, video) {
            return None;
        }
        let plane = handle.plane();
        let rows = plane.library_state(|state| state.gateways()).ok()?;
        let [row] = rows.as_slice() else { return None };
        let tokens = plane.tokens();
        let cache = plane.stream.lock().ok()?;
        let c = cache.as_ref()?;
        (Arc::ptr_eq(&self.store, &c.store)
            && same_route(row, &c.destination)
            && tokens.get(&row.gateway_id) == Some(&c.token)
            && row.moved_epoch.is_none()
            && !row.claim_owed
            && row.conf.is_some())
        .then_some(row.relay_custom)
    }

    pub(crate) fn send(&self, mut frames: Vec<Outgoing>, area: &Staging, single: bool) -> Outcome {
        let Some(handle) = self.owner.upgrade() else {
            return Outcome::Failed(frames);
        };
        let mut queued = BTreeMap::new();
        if single {
            let Ok(mut cache) = handle.plane().stream.lock() else {
                return Outcome::Failed(frames);
            };
            let Some(c) = cache
                .as_mut()
                .filter(|c| Arc::ptr_eq(&c.store, &self.store))
            else {
                return Outcome::Failed(frames);
            };
            let next = frames[0].bytes.len() as u64;
            if c.waiting.len() + 1 < GROUP_ITEMS
                && c.waiting_bytes() + next < GROUP_BYTES
                && area
                    .used()
                    .is_ok_and(|used| used.saturating_add(next) <= area.budget())
            {
                return Outcome::Stage(frames.remove(0));
            }
            queued = std::mem::take(&mut c.waiting);
        }

        let incoming: BTreeSet<_> = frames.iter().map(|f| f.name).collect();
        let mut video = self.video;
        let allow_video = permits(&handle, true);
        let mut parts: BTreeMap<_, _> = frames.into_iter().map(|f| (f.name, f)).collect();
        for (name, q) in &queued {
            if (!q.video || allow_video)
                && !parts.contains_key(name)
                && let Some(frame) = q.read(area)
            {
                video |= q.video;
                parts.insert(*name, frame);
            }
        }
        let (held, mut remaining) = self.transfer(&handle, video, parts.into_values().collect());
        if !queued.is_empty() {
            let released: Vec<_> = queued
                .keys()
                .filter(|n| held.contains(*n) && area.release(n).is_ok())
                .copied()
                .collect();
            if let Err(error) = handle
                .plane()
                .library_state(|state| state.unstage_many(&released))
            {
                tracing::debug!(%error, "could not clear staged library rows");
            }
        }
        remaining.retain(|f| incoming.contains(&f.name));
        if remaining.is_empty() {
            Outcome::Sent
        } else {
            Outcome::Failed(remaining)
        }
    }

    fn transfer(
        &self,
        handle: &HandleState,
        video: bool,
        mut frames: Vec<Outgoing>,
    ) -> (BTreeSet<Name>, Vec<Outgoing>) {
        let mut held = BTreeSet::new();
        let names: Vec<_> = frames.iter().map(|f| f.name).collect();
        if self.allowed(handle, video).is_none() {
            return (held, frames);
        }
        let Ok(missing) = self.store.exists(&names) else {
            return (held, frames);
        };
        let missing: BTreeSet<_> = missing.into_iter().collect();
        held.extend(names.into_iter().filter(|n| !missing.contains(n)));
        frames.retain(|f| missing.contains(&f.name));
        if !frames.is_empty()
            && let Some(custom) = self.allowed(handle, video)
            && matches!(
                (self.store.selected_path(), custom),
                (SelectedPath::Direct, _) | (SelectedPath::CustomRelay, true)
            )
            && let Ok(answers) = self.store.bundle(&frames)
        {
            held.extend(
                answers
                    .into_iter()
                    .filter(|(n, a)| missing.contains(n) && a.acknowledged())
                    .map(|(n, _)| n),
            );
            frames.retain(|f| !held.contains(&f.name));
        }
        (held, frames)
    }
}

impl Connection {
    fn waiting_bytes(&self) -> u64 {
        self.waiting
            .values()
            .map(|q| u64::from(q.reference.len))
            .sum()
    }
}

impl Queued {
    fn read(&self, area: &Staging) -> Option<Outgoing> {
        let Ref {
            name, digest, len, ..
        } = self.reference;
        let mut bytes = Vec::with_capacity(len as usize);
        std::fs::File::open(area.path_of(&name))
            .ok()?
            .take(u64::from(len) + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        (bytes.len() == len as usize && Digest::of(&bytes) == digest).then_some(Outgoing {
            name,
            digest,
            bytes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publishing_records_keeps_the_route_but_repairing_or_moving_changes_it() {
        let row = Gateway::paired("g".into(), vec![], None, false, "home".into(), 1, 0);
        let mut updated = row.clone();
        updated.generation += 1;
        updated.checked_ms = Some(1);
        assert!(same_route(&row, &updated));
        updated.epoch += 1;
        assert!(!same_route(&row, &updated));
        updated.epoch = row.epoch;
        updated.addrs.push("new".into());
        assert!(!same_route(&row, &updated));
        updated.addrs.clear();
        updated.relay_custom = true;
        assert!(!same_route(&row, &updated));
    }
}
