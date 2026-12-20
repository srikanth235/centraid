//! THE SHELF'S SERVICE (#1135, lane H2): a screen with no view and no tab that
//! runs for as long as the runtime does. It opens the vaults at launch.
//!
//! ## The launch
//!
//! The vaults are opened keyed from the phone's secrets, and the secrets are the
//! shell's: reading them is a round trip. So the launch is a short saga, each
//! step waiting for the shell's answer to the last:
//!
//! 1. read every secret the phone keeps (skipped when a screen already did);
//! 2. mount mobile storage with its device-only secret, then a debug build's demo seed is stored where a real seed lives;
//! 3. [`Shelf::survey`] asks each vault file which vault it is, and answers the
//!    writes the launch owes (the index a found recorded only in its marker);
//! 4. [`Shelf::open_all`] opens every vault, keyed when it can be.
//!
//! One batch is in flight at a time, so an answer finds its ops.
//!
//! Afterwards it hears the app's lifecycle: the app leaving the foreground
//! settles the crash window's markers, and the operating system asking for
//! memory back rests every vault but the one in front.

use std::collections::VecDeque;
use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use wire::screen_event::Kind as E;

use super::shelf::Shelf;
use crate::Registry;
use crate::custody::secrets::{self, VaultSecrets};
use crate::screen::{Ctx, Screen};

/// The service's route name.
pub const NAME: &str = "vault.shelf";

/// The service's route, for [`crate::Runtime::with_services`].
#[must_use]
pub fn route() -> wire::Route {
    wire::Route {
        screen: NAME.to_owned(),
        ..Default::default()
    }
}

/// The service, registered under [`NAME`].
#[must_use]
pub fn registry(shelf: &Arc<Shelf>, secrets: &VaultSecrets) -> Registry {
    let (shelf, secrets) = (Arc::clone(shelf), secrets.clone());
    Registry::default().with(NAME, move |_| {
        Some(Box::new(Service {
            shelf: Arc::clone(&shelf),
            secrets: secrets.clone(),
            launch: Launch::Idle,
            in_flight: None,
            waiting: VecDeque::new(),
        }) as Box<dyn Screen>)
    })
}

/// Where the launch is. A batch is what it waits for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Launch {
    /// Not begun, or no shelf to open.
    Idle,
    /// Waiting on the secrets, the demo seed or the owed writes.
    Waiting,
    /// The vaults are open.
    Ready,
}

/// What a batch's answer sets going next.
#[derive(Clone, Copy)]
enum Then {
    /// The cache is read: the demo seed, then the survey.
    AfterRead,
    Protect,
    /// The demo seed is stored: survey.
    Survey,
    /// The survey writes are complete.
    Open,
    /// Nothing follows: a settle's or a command's writes.
    Nothing,
}

const STORAGE_KEY: &str = "sqlcipher-root-v1";

struct Service {
    shelf: Arc<Shelf>,
    secrets: VaultSecrets,
    launch: Launch,
    /// The batch the shell is performing, and what its answer sets going.
    in_flight: Option<(Vec<wire::SecretOp>, Then)>,
    /// Batches that wait for it.
    waiting: VecDeque<(Vec<wire::SecretOp>, Then)>,
}

impl Service {
    /// Send `ops` now, or after the batch in flight.
    fn send(&mut self, ops: Vec<wire::SecretOp>, then: Then, ctx: &Ctx) -> Vec<wire::Effect> {
        if ops.is_empty() {
            return self.proceed(then, ctx);
        }
        if self.in_flight.is_some() {
            self.waiting.push_back((ops, then));
            return Vec::new();
        }
        self.in_flight = Some((ops.clone(), then));
        vec![secrets::effect(ops)]
    }

    /// The next step of the launch.
    fn proceed(&mut self, then: Then, ctx: &Ctx) -> Vec<wire::Effect> {
        match then {
            Then::AfterRead => {
                if !self.secrets.device_loaded() {
                    self.launch = Launch::Idle;
                    return Vec::new();
                }
                if cfg!(any(target_os = "android", target_os = "ios"))
                    && self.secrets.device_value(STORAGE_KEY).is_none()
                {
                    use rand::RngCore;
                    if !self
                        .shelf
                        .dir()
                        .is_some_and(centraid_vault::file::protection::Protection::can_initialize)
                    {
                        self.launch = Launch::Idle;
                        return Vec::new();
                    }
                    let mut bytes = zeroize::Zeroizing::new([0; 32]);
                    rand::rng().fill_bytes(bytes.as_mut());
                    let value = zeroize::Zeroizing::new(super::files::hex(bytes.as_ref()));
                    return self.send(
                        vec![VaultSecrets::device_set(STORAGE_KEY, &value)],
                        Then::Protect,
                        ctx,
                    );
                }
                self.proceed(Then::Protect, ctx)
            }
            Then::Protect => {
                if cfg!(any(target_os = "android", target_os = "ios"))
                    && self
                        .secrets
                        .device_value(STORAGE_KEY)
                        .and_then(|v| self.shelf.protect(&zeroize::Zeroizing::new(v)))
                        .is_none()
                {
                    self.launch = Launch::Idle;
                    return Vec::new();
                }
                if self.secrets.loaded()
                    && let Some(seed) = self.shelf.dev_seed()
                {
                    let seed = seed.trim().to_ascii_lowercase();
                    if secrets::is_seed(&seed) && self.secrets.seed().is_none() {
                        let ops = VaultSecrets::remember_seed(&seed, false).first();
                        return self.send(ops, Then::Survey, ctx);
                    }
                }
                self.proceed(Then::Survey, ctx)
            }
            Then::Survey => {
                let owed = self.shelf.survey();
                self.send(owed, Then::Open, ctx)
            }
            Then::Open => {
                self.shelf.open_all();
                self.launch = Launch::Ready;
                // THE SESSION IS OPEN: the first pass of a launch. The vaults a
                // pass runs on are the ones just opened, so it is asked here and
                // not when the app starts.
                self.secrets
                    .conductor()
                    .ask(ctx, wire::pass_asked::Ask::SessionOpened);
                Vec::new()
            }
            Then::Nothing => Vec::new(),
        }
    }

    fn begin(&mut self, ctx: &Ctx) -> Vec<wire::Effect> {
        if self.shelf.dir().is_none() || self.shelf.loaded() || self.launch != Launch::Idle {
            return Vec::new();
        }
        self.launch = Launch::Waiting;
        if self.secrets.loaded() {
            return self.proceed(Then::AfterRead, ctx);
        }
        self.send(VaultSecrets::load_ops(), Then::AfterRead, ctx)
    }

    fn answered(&mut self, batched: &wire::SecretBatched, ctx: &Ctx) -> Vec<wire::Effect> {
        let Some((ops, then)) = self.in_flight.take() else {
            return Vec::new();
        };
        self.secrets.absorb(&ops, &batched.answers);
        let mut effects = self.proceed(then, ctx);
        if self.in_flight.is_none()
            && let Some((ops, then)) = self.waiting.pop_front()
        {
            effects.extend(self.send(ops, then, ctx));
        }
        effects
    }
}

impl Screen for Service {
    fn update(&mut self, event: wire::ScreenEvent, ctx: &Ctx) -> Vec<wire::Effect> {
        match event.kind {
            Some(E::Appeared(_)) => self.begin(ctx),
            Some(E::EffectResult(result)) => match result.outcome {
                Some(wire::effect_result::Outcome::Secrets(batched)) => {
                    self.answered(&batched, ctx)
                }
                Some(wire::effect_result::Outcome::Failed(_)) => {
                    self.answered(&wire::SecretBatched::default(), ctx)
                }
                _ => Vec::new(),
            },
            Some(E::DataChanged(changed)) => {
                if changed
                    .tables
                    .iter()
                    .any(|table| table == centraid_core::vaults::SHELF_TABLE)
                    && self.shelf.take_restored()
                {
                    self.secrets
                        .conductor()
                        .ask(ctx, wire::pass_asked::Ask::RestoreFinished);
                }
                Vec::new()
            }
            Some(E::MemoryWarning(_)) => {
                if self.launch == Launch::Ready {
                    self.shelf.rest();
                }
                Vec::new()
            }
            Some(E::Lifecycle(lifecycle))
                if lifecycle.foreground && self.launch == Launch::Idle =>
            {
                self.begin(ctx)
            }
            Some(E::Lifecycle(lifecycle)) if self.launch == Launch::Ready => {
                if lifecycle.foreground {
                    return Vec::new();
                }
                let owed = self.shelf.settle();
                self.send(owed, Then::Nothing, ctx)
            }
            _ => Vec::new(),
        }
    }

    fn view(&self, _ctx: &Ctx) -> wire::ViewState {
        wire::ViewState::default()
    }
}
