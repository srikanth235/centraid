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
//!
//! A vault a restored one replaced leaves keys and tokens in the phone's stores
//! ([`Shelf::leaving_ops`]). They are deleted batch by batch, once the vaults are open and whenever
//! the shelf changes; a batch the stores refused is tried again at the next of these.

use std::collections::VecDeque;
use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_vault::file::protection::Protection;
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
            prompt: None,
            in_flight: None,
            waiting: VecDeque::new(),
            removing: Vec::new(),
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
    Protect(Storage),
    /// The demo seed is stored: survey.
    Survey,
    Restore,
    /// The survey writes are complete.
    Open(Option<Issue>),
    /// Nothing follows: a settle's or a command's writes.
    Nothing,
    /// What a removed vault left was deleted: whatever of it still stands.
    Removed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Storage {
    Original,
    Recovered,
    NewRestore,
}

impl Storage {
    fn slot(self) -> &'static str {
        match self {
            Self::Original => "sqlcipher-root-v1",
            Self::Recovered | Self::NewRestore => "sqlcipher-recovery-v1",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Issue {
    Damaged,
    Key,
    Unavailable,
    PartialDamage,
    PartialUnavailable,
}

struct Service {
    shelf: Arc<Shelf>,
    secrets: VaultSecrets,
    launch: Launch,
    prompt: Option<(Issue, Option<u64>)>,
    /// The batch the shell is performing, and what its answer sets going.
    in_flight: Option<(Vec<wire::SecretOp>, Then)>,
    /// Batches that wait for it.
    waiting: VecDeque<(Vec<wire::SecretOp>, Then)>,
    /// The deletes of a removed vault's keys that are out.
    removing: Vec<wire::SecretOp>,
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

    fn remove_left(&mut self, ctx: &Ctx) -> Vec<wire::Effect> {
        if self.launch != Launch::Ready || !self.removing.is_empty() {
            return Vec::new();
        }
        self.removing = self.shelf.leaving_ops();
        self.send(self.removing.clone(), Then::Removed, ctx)
    }

    fn report(&mut self, issue: Issue) -> Vec<wire::Effect> {
        self.prompt = Some((issue, None));
        let topic = match issue {
            Issue::Damaged => "vault.damaged",
            Issue::Key => "vault.key-missing",
            Issue::Unavailable => "vault.unavailable",
            Issue::PartialDamage => "vault.partial-damage",
            Issue::PartialUnavailable => "vault.partial-unavailable",
        };
        vec![wire::Effect {
            kind: Some(wire::effect::Kind::Announce(wire::Announce {
                topic: topic.into(),
            })),
        }]
    }

    fn prepare(&mut self, storage: Storage, ctx: &Ctx) -> Vec<wire::Effect> {
        let dir = match storage {
            Storage::Original => self.shelf.dir().map(std::path::Path::to_path_buf),
            Storage::Recovered | Storage::NewRestore => self.shelf.recovery_dir(),
        };
        let next = Then::Protect(storage);
        let slot = storage.slot();
        let restore = storage == Storage::NewRestore;
        let Some(dir) = dir else {
            return self.report(Issue::Unavailable);
        };
        if restore && dir.is_dir() {
            let suffix = super::files::hex(&rand::random::<[u8; 16]>());
            let preserved = dir.with_file_name(format!(".locked-{suffix}"));
            if std::fs::rename(&dir, preserved).is_err() {
                return self.report(Issue::Unavailable);
            }
        }
        if let Some(existing) = self.secrets.device_value(slot)
            && (!restore || existing.len() == 64 && existing.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return self.proceed(next, ctx);
        }
        if !Protection::can_initialize(&dir) {
            return self.report(Issue::Key);
        }
        use rand::RngCore;
        let mut bytes = zeroize::Zeroizing::new([0; 32]);
        rand::rng().fill_bytes(bytes.as_mut());
        let value = zeroize::Zeroizing::new(super::files::hex(bytes.as_ref()));
        self.send(vec![VaultSecrets::device_set(slot, &value)], next, ctx)
    }

    fn enter_restore(&mut self) -> Vec<wire::Effect> {
        self.shelf.open_all();
        self.launch = Launch::Ready;
        vec![wire::Effect {
            kind: Some(wire::effect::Kind::OpenRoute(wire::OpenRoute {
                route: Some(crate::custody::routes::restore()),
            })),
        }]
    }

    fn resume(&mut self, issue: Issue, ctx: &Ctx) -> Vec<wire::Effect> {
        match issue {
            Issue::Damaged => self.enter_restore(),
            Issue::Key => self.prepare(Storage::NewRestore, ctx),
            Issue::Unavailable => self.send(VaultSecrets::load_ops(), Then::AfterRead, ctx),
            Issue::PartialDamage | Issue::PartialUnavailable => Vec::new(),
        }
    }

    fn restore_copy(&mut self, ctx: &Ctx) -> Vec<wire::Effect> {
        if self.secrets.device_loaded() {
            return self.prepare(Storage::NewRestore, ctx);
        }
        let mut ops = vec![VaultSecrets::set_aside_op()];
        ops.extend(VaultSecrets::load_ops());
        self.send(ops, Then::Restore, ctx)
    }

    /// The next step of the launch.
    fn proceed(&mut self, then: Then, ctx: &Ctx) -> Vec<wire::Effect> {
        match then {
            Then::AfterRead => {
                if !self.secrets.device_loaded() {
                    return self.report(Issue::Unavailable);
                }
                let recovery = self
                    .shelf
                    .recovery_dir()
                    .is_some_and(|d| !super::files::vault_files(&d).is_empty());
                if recovery {
                    return self.prepare(Storage::Recovered, ctx);
                }
                if cfg!(any(target_os = "ios", target_os = "android"))
                    || self
                        .shelf
                        .dir()
                        .is_some_and(|d| !Protection::can_initialize(d))
                {
                    return self.prepare(Storage::Original, ctx);
                }
                self.after_protection(ctx)
            }
            Then::Protect(storage) => {
                let Some(value) = self.secrets.device_value(storage.slot()) else {
                    return self.report(Issue::Unavailable);
                };
                if let Err(issue) = self.shelf.protect(
                    &zeroize::Zeroizing::new(value),
                    storage != Storage::Original,
                ) {
                    return self.report(issue);
                }
                if storage == Storage::NewRestore {
                    return self.enter_restore();
                }
                self.after_protection(ctx)
            }
            Then::Restore => {
                if !self.secrets.device_loaded() {
                    return self.report(Issue::Unavailable);
                }
                self.prepare(Storage::NewRestore, ctx)
            }
            Then::Survey => {
                let owed = self.shelf.survey();
                let issue = self.shelf.launch_issue();
                if let Some(problem @ (Issue::Damaged | Issue::Unavailable)) = issue {
                    return self.report(problem);
                }
                self.send(owed, Then::Open(issue), ctx)
            }
            Then::Open(issue) => {
                self.shelf.open_all();
                self.launch = Launch::Ready;
                // THE SESSION IS OPEN: the first pass of a launch. The vaults a
                // pass runs on are the ones just opened, so it is asked here and
                // not when the app starts.
                self.secrets
                    .conductor()
                    .ask(ctx, wire::pass_asked::Ask::SessionOpened);
                let mut effects = self.remove_left(ctx);
                effects.extend(issue.map_or_else(Vec::new, |problem| self.report(problem)));
                effects
            }
            Then::Nothing => Vec::new(),
            Then::Removed => {
                let sent = std::mem::take(&mut self.removing);
                let left = self.shelf.leaving_ops();
                if left.is_empty() || left == sent {
                    return Vec::new();
                }
                self.removing = left.clone();
                self.send(left, Then::Removed, ctx)
            }
        }
    }

    fn after_protection(&mut self, ctx: &Ctx) -> Vec<wire::Effect> {
        if self.secrets.loaded()
            && let Some(seed) = self.shelf.dev_seed()
        {
            let seed = seed.trim().to_ascii_lowercase();
            if secrets::is_seed(&seed) && self.secrets.seed().is_none() {
                return self.send(
                    VaultSecrets::remember_seed(&seed, false).first(),
                    Then::Survey,
                    ctx,
                );
            }
        }
        self.proceed(Then::Survey, ctx)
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
    fn effects_numbered(&mut self, ids: &[Option<u64>]) {
        if let Some((_, id @ None)) = &mut self.prompt {
            *id = ids.first().copied().flatten();
        }
    }
    fn update(&mut self, event: wire::ScreenEvent, ctx: &Ctx) -> Vec<wire::Effect> {
        match event.kind {
            Some(E::Appeared(_)) => self.begin(ctx),
            Some(E::EffectResult(result))
                if self
                    .prompt
                    .is_some_and(|(_, id)| id == Some(result.effect_id)) =>
            {
                let Some((issue, _)) = self.prompt.take() else {
                    return Vec::new();
                };
                match result.outcome {
                    Some(wire::effect_result::Outcome::Done(_)) => self.resume(issue, ctx),
                    Some(wire::effect_result::Outcome::VaultRestoreChosen(_))
                        if matches!(issue, Issue::Unavailable) =>
                    {
                        self.restore_copy(ctx)
                    }
                    _ => self.report(issue),
                }
            }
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
                if !changed
                    .tables
                    .iter()
                    .any(|table| table == centraid_core::vaults::SHELF_TABLE)
                {
                    return Vec::new();
                }
                if self.shelf.take_restored() {
                    self.secrets
                        .conductor()
                        .ask(ctx, wire::pass_asked::Ask::RestoreFinished);
                }
                self.remove_left(ctx)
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
                let mut effects = self.send(owed, Then::Nothing, ctx);
                effects.extend(self.remove_left(ctx));
                effects
            }
            _ => Vec::new(),
        }
    }

    fn view(&self, _ctx: &Ctx) -> wire::ViewState {
        wire::ViewState::default()
    }
}
