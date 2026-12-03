use std::sync::{Arc, Weak};

use centraid_gateway::client::SelectedPath;
use centraid_gateway::rules::ids::Token;
use centraid_media::sealed::Class;
use centraid_vault::backup::state::Gateway;
use centraid_vault::backup::store::{Outgoing, Store};

use super::drive::Conditions;
use super::link::GatewayStore;
use crate::handle::HandleState;
use crate::stage::Upload;

pub(super) struct Connection {
    destination: Gateway,
    token: Token,
    store: Arc<GatewayStore>,
}

impl std::fmt::Debug for Connection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Connection").finish_non_exhaustive()
    }
}

fn permits(handle: &HandleState, video: bool) -> bool {
    let conditions = Conditions::remembered(handle.plane(), false);
    !conditions.metered && conditions.admits(Class::Originals, video)
}

pub(crate) fn open(owner: Weak<HandleState>, media_type: &str) -> Option<Upload> {
    let handle = owner.upgrade()?;
    let video = !media_type.trim().to_ascii_lowercase().starts_with("image/");
    if !permits(&handle, video) {
        return None;
    }
    let plane = handle.plane();
    let destinations = plane.state().ok()?.gateways().ok()?;
    let [destination] = destinations.as_slice() else {
        return None;
    };
    if destination.moved_epoch.is_some() || destination.claim_owed || destination.conf.is_none() {
        return None;
    }
    let token = *plane.tokens().get(&destination.gateway_id)?;
    let mut cache = plane.stream.lock().ok()?;
    if cache
        .as_ref()
        .is_none_or(|c| c.destination != *destination || c.token != token)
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
            token,
            store: Arc::new(store),
        });
    }
    let store = Arc::clone(&cache.as_ref()?.store);
    let custom = destination.relay_custom;
    let epoch = destination.epoch;
    Some(Box::new(move |frame| {
        let Some(handle) = owner.upgrade() else {
            return false;
        };
        let plane = handle.plane();
        if !permits(&handle, video) || plane.tokens().get(store.gateway_id()) != Some(&token) {
            return false;
        }
        let Some(row) = plane
            .state()
            .ok()
            .and_then(|s| s.gateway(store.gateway_id()).ok().flatten())
        else {
            return false;
        };
        if row.moved_epoch.is_some()
            || row.epoch != epoch
            || row.claim_owed
            || row.relay_custom != custom
        {
            return false;
        }
        upload(&store, frame, custom)
    }))
}

fn upload(store: &GatewayStore, frame: &Outgoing, custom: bool) -> bool {
    let Ok(missing) = store.exists(&[frame.name]) else {
        return false;
    };
    if missing.is_empty() {
        return true;
    }
    match store.selected_path() {
        SelectedPath::Direct => {}
        SelectedPath::CustomRelay if custom => {}
        _ => return false,
    }
    store.bundle(std::slice::from_ref(frame)).is_ok_and(|answers| {
        matches!(answers.as_slice(), [(name,answer)] if *name == frame.name && answer.acknowledged())
    })
}
