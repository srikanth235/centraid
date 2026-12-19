//! The runtime: route stacks, screen instances, timers and the re-render rule.
//!
//! One [`Runtime`] per core, attached with `Handle::attach_screens`. It holds
//! no reference to the handle between calls; the core hands it a
//! [`ScreenCtx`] each time it is driven (a `Request::Screen`, a change event or
//! a wake — see `centraid_core::screens`).
//!
//! ## The re-render rule
//!
//! Every `load` a screen does records the tables it read. A change event for
//! one of them sends that screen [`wire::DataChanged`], and the screen loads
//! again. A view is pushed only if it differs from the last one sent, so the
//! echo of a screen's own `act` is not a second redraw.
//!
//! ## Timers
//!
//! A timer is a deadline in the runtime and a wake scheduled on the core's
//! tokio runtime. A wake fires every timer that is due; a timer cancelled or
//! owned by a closed screen simply is not there when the wake comes.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Mutex;
use std::time::Instant;

use centraid_api_proto::core_v1 as wire;
use centraid_core::screens::{ScreenCtx, ScreenHost};
use centraid_core::{CoreError, Result};
use prost::Message;

use crate::registry::Registry;
use crate::screen::{Ctx, Environment, Screen, TimerOp};
use crate::strings::Locale;

struct Instance {
    route: wire::Route,
    /// A service has no view and no place in any tab (see
    /// [`Runtime::with_services`]).
    service: bool,
    screen: Box<dyn Screen>,
    /// Every table any of this screen's loads read.
    tables: BTreeSet<String>,
    revision: u64,
    /// The last view sent, encoded with `revision` zeroed, to tell a redraw
    /// from an echo.
    last: Vec<u8>,
    view: wire::ViewState,
}

struct Tab {
    id: String,
    stack: Vec<u64>,
}

/// Words the band for the tabs that exist: `(locale, tab ids in order, selected)`.
/// The shell lane supplies it; a runtime without one has no band.
pub type BandFn = fn(Locale, &[String], &str) -> wire::ShellBand;

struct State {
    /// What the phone said about alerts, for every screen's row (`kit::permission::AlertBoard`).
    alerts: crate::kit::permission::AlertBoard,
    band: Option<BandFn>,
    next_instance: u64,
    next_effect: u64,
    instances: BTreeMap<u64, Instance>,
    tabs: Vec<Tab>,
    selected: String,
    nav_revision: u64,
    timers: BTreeMap<(u64, String), Instant>,
    /// Runtime-issued instance-zero owned clears whose shell acknowledgements are expected.
    runtime_owned_clipboard_clears: BTreeSet<u64>,
    /// Jobs running off the lock: the instance that asked and the tag it gave.
    jobs: BTreeMap<u64, (u64, String)>,
    next_job: u64,
    env: Environment,
    /// Where the member's units choice is read from before every update (`kit::quantity::stored`).
    units: Option<crate::custody::secrets::VaultSecrets>,
    started: bool,
    /// The vault the open tabs were made for. A shelf whose foreground is
    /// another is a switch the tabs have not followed yet (see
    /// [`Runtime::follow_foreground`]).
    foreground: Option<String>,
    /// Topics screens announced during the update in flight, relayed to every
    /// open screen by [`Runtime::settle`].
    announced: Vec<String>,
    /// The route names of the screens opened during the update in flight,
    /// relayed to the services by [`Runtime::settle`].
    opened: Vec<String>,
}

/// How many times one call lets the services answer what the last answer
/// left to settle.
const SETTLE_ROUNDS: usize = 8;

/// The screen runtime.
pub struct Runtime {
    registry: Registry,
    roots: Vec<(String, wire::Route)>,
    services: Vec<wire::Route>,
    state: Mutex<State>,
}

impl Runtime {
    /// A runtime over `registry`, with one root route per tab, in tab order.
    /// The first tab is selected.
    #[must_use]
    pub fn new(registry: Registry, roots: Vec<(String, wire::Route)>) -> Self {
        let selected = roots
            .first()
            .map(|(tab, _)| tab.clone())
            .unwrap_or_default();
        Self {
            registry,
            roots,
            services: Vec::new(),
            state: Mutex::new(State {
                alerts: crate::kit::permission::AlertBoard::default(),
                band: None,
                next_instance: 1,
                next_effect: 1,
                instances: BTreeMap::new(),
                tabs: Vec::new(),
                selected,
                nav_revision: 0,
                timers: BTreeMap::new(),
                runtime_owned_clipboard_clears: BTreeSet::new(),
                jobs: BTreeMap::new(),
                next_job: 1,
                env: Environment::default(),
                units: None,
                started: false,
                foreground: None,
                announced: Vec::new(),
                opened: Vec::new(),
            }),
        }
    }

    /// The board every notification producer writes to and the notification service reads
    /// (`AlertBoard::offer`, `AlertBoard::ask`).
    #[must_use]
    pub fn alerts(&self) -> crate::kit::permission::AlertBoard {
        self.lock().alerts.clone()
    }

    /// Screens that run for as long as the runtime does, with no view and no
    /// tab: the pass scheduler, which must hear the app's lifecycle, the
    /// environment and the tables it read whether or not any page is open
    /// (#1135, lane H2). Opened by the first call, before the roots; they hear
    /// every broadcast, are never popped or closed, and a view they return is
    /// ignored. Their effects reach the shell as any screen's do.
    #[must_use]
    pub fn with_services(mut self, services: Vec<wire::Route>) -> Self {
        self.services = services;
        self
    }

    /// Read the member's units choice (`kit::quantity::stored`) from `secrets`, the phone's
    /// store, before every update, so any screen's `Ctx::units` sees the live choice.
    #[must_use]
    pub fn with_units(self, secrets: &crate::custody::secrets::VaultSecrets) -> Self {
        self.lock().units = Some(secrets.clone());
        self
    }

    /// Frame every tab root with a band (`Navigation.band`), worded by `band`
    /// for the tabs that exist.
    #[must_use]
    pub fn with_band(self, band: BandFn) -> Self {
        self.lock().band = Some(band);
        self
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn bad(detail: impl Into<String>) -> CoreError {
        CoreError::InvalidRequest {
            detail: detail.into(),
        }
    }

    fn navigation(state: &State) -> wire::Navigation {
        wire::Navigation {
            selected_tab: state.selected.clone(),
            tabs: state
                .tabs
                .iter()
                .map(|tab| wire::TabStack {
                    tab: tab.id.clone(),
                    entries: tab
                        .stack
                        .iter()
                        .filter_map(|id| {
                            state.instances.get(id).map(|instance| wire::StackEntry {
                                instance: *id,
                                route: Some(instance.route.clone()),
                            })
                        })
                        .collect(),
                })
                .collect(),
            revision: state.nav_revision,
            band: state.band.map(|band| {
                let tabs: Vec<String> = state.tabs.iter().map(|tab| tab.id.clone()).collect();
                band(state.env.locale, &tabs, &state.selected)
            }),
        }
    }

    /// Make a screen for `route`, give it its first event and record it.
    fn open(
        &self,
        state: &mut State,
        core: &dyn ScreenCtx,
        route: wire::Route,
        service: bool,
        out: &mut wire::ScreenUpdate,
    ) -> Result<u64> {
        let screen = self
            .registry
            .build(&route)
            .ok_or_else(|| Self::bad(format!("no screen is registered as `{}`", route.screen)))?;
        let id = state.next_instance;
        state.next_instance += 1;
        if !service {
            state.opened.push(route.screen.clone());
        }
        state.instances.insert(
            id,
            Instance {
                route,
                service,
                screen,
                tables: BTreeSet::new(),
                revision: 0,
                last: Vec::new(),
                view: wire::ViewState::default(),
            },
        );
        Self::dispatch(
            state,
            core,
            id,
            wire::ScreenEvent {
                kind: Some(wire::screen_event::Kind::Appeared(wire::Appeared {})),
            },
            out,
        );
        Ok(id)
    }

    /// Drop an instance and what it owned.
    fn close(state: &mut State, core: &dyn ScreenCtx, id: u64, out: &mut wire::ScreenUpdate) {
        if let Some(mut instance) = state.instances.remove(&id) {
            instance.screen.closing(core);
            out.closed.push(id);
            // WHAT AN INSTANCE SAID EARLIER IN THIS UPDATE DIES WITH IT: a view
            // or an effect for a screen the same update closes would be drawn
            // or performed for nothing.
            out.views.retain(|view| view.instance != id);
            // ...EXCEPT A WITHDRAWN PROMPT: the screen's goodbye asked the shell to
            // take down the OS prompt it raised, and that must outlive the screen.
            out.effects
                .retain(|effect| effect.instance != id || Self::withdraws_prompt(effect));
        }
        state.timers.retain(|(owner, _), _| *owner != id);
        state.jobs.retain(|_, (owner, _)| *owner != id);
    }

    /// Whether an effect only takes down an OS prompt a screen raised (the
    /// owner check's `cancel`): the one effect a screen may still ask as it goes.
    fn withdraws_prompt(request: &wire::EffectRequest) -> bool {
        matches!(
            &request.effect,
            Some(wire::Effect { kind: Some(wire::effect::Kind::OwnerCheck(check)) }) if check.cancel
        )
    }

    /// Tell a screen it is being popped: its last chance to write what the
    /// member typed. Only the writes it makes survive; the view and any effect
    /// it asks for are dropped with the screen, except the withdrawal of a
    /// prompt it had up (the Face ID sheet must not outlive Locker).
    fn leave(state: &mut State, core: &dyn ScreenCtx, id: u64, out: &mut wire::ScreenUpdate) {
        let mut said = wire::ScreenUpdate::default();
        Self::dispatch(
            state,
            core,
            id,
            wire::ScreenEvent {
                kind: Some(wire::screen_event::Kind::Left(wire::Left {})),
            },
            &mut said,
        );
        out.effects
            .extend(said.effects.into_iter().filter(Self::withdraws_prompt));
    }

    /// Select `tab`. The tab that goes out of view is told (`TabHidden`) so a
    /// screen with an OS prompt up withdraws it.
    fn select(state: &mut State, core: &dyn ScreenCtx, tab: &str, out: &mut wire::ScreenUpdate) {
        if state.selected == tab {
            return;
        }
        let hidden: Vec<u64> = state
            .tabs
            .iter()
            .find(|candidate| candidate.id == state.selected)
            .map(|candidate| candidate.stack.clone())
            .unwrap_or_default();
        state.selected = tab.to_owned();
        for id in hidden {
            Self::dispatch(
                state,
                core,
                id,
                wire::ScreenEvent {
                    kind: Some(wire::screen_event::Kind::TabHidden(wire::TabHidden {})),
                },
                out,
            );
        }
    }

    /// Run one event through one screen and collect everything that came of it.
    fn dispatch(
        state: &mut State,
        core: &dyn ScreenCtx,
        id: u64,
        event: wire::ScreenEvent,
        out: &mut wire::ScreenUpdate,
    ) {
        // A refusal can advance a pass to another vault. Keep that chain off the stack.
        let mut refused = VecDeque::new();
        Self::dispatch_one(state, core, id, event, out, &mut refused);
        while let Some(done) = refused.pop_front() {
            Self::dispatch_one(
                state,
                core,
                id,
                wire::ScreenEvent {
                    kind: Some(wire::screen_event::Kind::OffThreadDone(done)),
                },
                out,
                &mut refused,
            );
        }
    }

    fn dispatch_one(
        state: &mut State,
        core: &dyn ScreenCtx,
        id: u64,
        event: wire::ScreenEvent,
        out: &mut wire::ScreenUpdate,
        refused: &mut VecDeque<wire::OffThreadDone>,
    ) {
        let mut env = state.env.clone();
        env.units = state.units.as_ref().and_then(crate::kit::quantity::stored);
        env.show_details = state
            .units
            .as_ref()
            .is_none_or(crate::kit::permission::details_shown);
        let alerts = state.alerts.clone();
        let Some(instance) = state.instances.get_mut(&id) else {
            return;
        };
        let ctx = Ctx::new(core, &env).with_alerts(alerts.clone());
        let effects = instance.screen.update(event, &ctx);
        let done = ctx.finish();
        instance.tables.extend(done.tables);
        // THE EFFECTS ARE NUMBERED, AND THE SCREEN TOLD, BEFORE ANYTHING IT POSTED IS DELIVERED:
        // a post can come straight back to this screen, and its answer to that must not be taken
        // for the numbering of this update's effects. An effect the runtime keeps for itself has
        // no number.
        let kept_by_runtime =
            |effect: &wire::Effect| matches!(effect.kind, Some(wire::effect::Kind::SelectTab(_)));
        let numbers: Vec<Option<u64>> = effects
            .iter()
            .map(|effect| {
                (!kept_by_runtime(effect)).then(|| {
                    let number = state.next_effect;
                    state.next_effect += 1;
                    number
                })
            })
            .collect();
        instance.screen.effects_numbered(&numbers);

        if !instance.service {
            let view_ctx = Ctx::new(core, &env).with_alerts(alerts);
            let mut view = instance.screen.view(&view_ctx);
            view.instance = id;
            view.revision = 0;
            let encoded = view.encode_to_vec();
            if encoded != instance.last {
                instance.revision += 1;
                instance.last = encoded;
            }
            view.revision = instance.revision;
            if view != instance.view {
                instance.view = view.clone();
                out.views.push(view);
            }
        }

        for op in done.timers {
            match op {
                TimerOp::Start(name, after) => {
                    state.timers.insert((id, name), Instant::now() + after);
                    core.wake_after(after);
                }
                TimerOp::Cancel(name) => {
                    state.timers.remove(&(id, name));
                }
            }
        }
        // WHAT THIS SCREEN HANDED TO OTHERS (a picker's pick, a service's news, a wake): delivered
        // now, so one re-render carries both screens' views.
        for (screen, post) in done.posts {
            let targets: Vec<u64> = state
                .instances
                .iter()
                .filter(|(other, instance)| **other != id && instance.route.screen == screen)
                .map(|(other, _)| *other)
                .collect();
            for target in targets {
                Self::dispatch(state, core, target, post.clone(), out);
            }
        }
        if done.redraw_all {
            let targets: Vec<u64> = state
                .instances
                .keys()
                .copied()
                .filter(|other| *other != id)
                .collect();
            for target in targets {
                Self::dispatch(
                    state,
                    core,
                    target,
                    wire::ScreenEvent {
                        kind: Some(wire::screen_event::Kind::EnvironmentChanged(
                            wire::EnvironmentChanged {},
                        )),
                    },
                    out,
                );
            }
        }
        for (tag, work) in done.jobs {
            let job = state.next_job;
            state.next_job += 1;
            match core.off_thread(job, work) {
                Ok(()) => {
                    state.jobs.insert(job, (id, tag));
                }
                Err(error) => refused.push_back(wire::OffThreadDone {
                    tag,
                    bytes: wire::VaultCalled {
                        error: Some(error.to_wire()),
                        response: Vec::new(),
                    }
                    .encode_to_vec(),
                }),
            }
        }
        for (effect, number) in effects.into_iter().zip(numbers) {
            if let Some(wire::effect::Kind::Announce(note)) = &effect.kind {
                state.announced.push(note.topic.clone());
            }
            // A TAB SELECTION IS THE RUNTIME'S OWN: the selection moves here and
            // the shell hears the new `Navigation`; nothing is performed on the
            // platform, so no destination is ever named in Swift or Kotlin.
            if let Some(wire::effect::Kind::SelectTab(select)) = &effect.kind {
                if state.tabs.iter().any(|tab| tab.id == select.tab) && state.selected != select.tab
                {
                    Self::select(state, core, &select.tab, out);
                    state.nav_revision += 1;
                    out.navigation = Some(Self::navigation(state));
                }
                continue;
            }
            let Some(effect_id) = number else {
                continue;
            };
            out.effects.push(wire::EffectRequest {
                effect_id,
                instance: id,
                effect: Some(effect),
            });
        }
    }

    /// Open every tab's root, once.
    fn start(
        &self,
        state: &mut State,
        core: &dyn ScreenCtx,
        out: &mut wire::ScreenUpdate,
    ) -> Result<()> {
        if state.started {
            return Ok(());
        }
        state.started = true;
        for route in &self.services {
            self.open(state, core, route.clone(), true, out)?;
        }
        for (tab, route) in &self.roots {
            let id = self.open(state, core, route.clone(), false, out)?;
            state.tabs.push(Tab {
                id: tab.clone(),
                stack: vec![id],
            });
        }
        state.nav_revision += 1;
        Ok(())
    }

    fn navigate(
        &self,
        state: &mut State,
        core: &dyn ScreenCtx,
        nav: &wire::NavEvent,
        out: &mut wire::ScreenUpdate,
    ) -> Result<()> {
        use wire::nav_event::Kind as N;
        let tab_index = |state: &State, tab: &str| {
            state
                .tabs
                .iter()
                .position(|candidate| candidate.id == tab)
                .ok_or_else(|| Self::bad(format!("there is no tab `{tab}`")))
        };
        let kind = nav
            .kind
            .as_ref()
            .ok_or_else(|| Self::bad("an empty navigation event"))?;
        match kind {
            N::Push(push) => {
                let index = tab_index(state, &push.tab)?;
                let route = push
                    .route
                    .clone()
                    .ok_or_else(|| Self::bad("a push without a route"))?;
                let id = self.open(state, core, route, false, out)?;
                state.tabs[index].stack.push(id);
                Self::select(state, core, &push.tab, out);
            }
            N::Popped(popped) => {
                let index = tab_index(state, &popped.tab)?;
                let stack = &mut state.tabs[index].stack;
                // Never the root: a tab's root is what a pop returns to.
                let Some(at) = stack
                    .iter()
                    .position(|id| *id == popped.instance)
                    .filter(|at| *at > 0)
                else {
                    return Ok(());
                };
                let gone = stack.split_off(at);
                Self::close_all(state, core, &gone, out);
            }
            N::SelectTab(select) => {
                tab_index(state, &select.tab)?;
                Self::select(state, core, &select.tab, out);
            }
            N::PopToRoot(pop) => {
                let index = tab_index(state, &pop.tab)?;
                let gone = state.tabs[index].stack.split_off(1);
                Self::close_all(state, core, &gone, out);
            }
        }
        state.nav_revision += 1;
        out.navigation = Some(Self::navigation(state));
        Ok(())
    }

    /// Tell each popped screen it is leaving, then drop it.
    fn close_all(
        state: &mut State,
        core: &dyn ScreenCtx,
        gone: &[u64],
        out: &mut wire::ScreenUpdate,
    ) {
        for id in gone {
            Self::leave(state, core, *id, out);
            Self::close(state, core, *id, out);
        }
    }

    /// Send `event` to every screen `wants` picks.
    fn broadcast(
        state: &mut State,
        core: &dyn ScreenCtx,
        wants: impl Fn(&Instance) -> Option<wire::ScreenEvent>,
        out: &mut wire::ScreenUpdate,
    ) {
        let work: Vec<(u64, wire::ScreenEvent)> = state
            .instances
            .iter()
            .filter_map(|(id, instance)| wants(instance).map(|event| (*id, event)))
            .collect();
        for (id, event) in work {
            Self::dispatch(state, core, id, event, out);
        }
    }

    /// MAKE THE TABS FOLLOW THE VAULT IN FRONT.
    ///
    /// The shelf behind the core ([`ScreenCtx::vaults`]) decides which vault
    /// every read and write goes to, so the screens need no change of their own
    /// — but a screen that loaded one vault's rows must not go on showing them
    /// over another's. It runs at the end of every call, change, wake and finished job, when:
    ///
    /// * the shelf's foreground is not the one the tabs were made for (a vault
    ///   founded, the one in front forgotten, a launch that has just opened
    ///   its vaults): the screens are closed WITHOUT that last event, because
    ///   the vault they would write it to is gone or is not the one they were
    ///   typed in.
    ///
    /// Each tab's root is closed with everything stacked over it and
    /// opened again, the selected tab stays selected, and the shell draws an
    /// ordinary update. Services are not touched: they hold no vault's rows.
    fn follow_foreground(
        &self,
        state: &mut State,
        core: &dyn ScreenCtx,
        out: &mut wire::ScreenUpdate,
    ) {
        let Some(vaults) = core.vaults() else {
            return;
        };
        let now = vaults.foreground_id();
        if !state.started || now == state.foreground {
            return;
        }
        if let Some(previous) = state.foreground.as_deref() {
            let effect_id = state.next_effect;
            state.next_effect += 1;
            state.runtime_owned_clipboard_clears.insert(effect_id);
            out.effects.push(wire::EffectRequest {
                effect_id,
                instance: 0,
                effect: Some(wire::Effect {
                    kind: Some(wire::effect::Kind::ClipboardClearOwned(
                        wire::ClipboardClearOwned {
                            vault_id: previous.to_owned(),
                        },
                    )),
                }),
            });
        }
        state.foreground = now;
        let mut reopened = Vec::new();
        for tab in 0..state.tabs.len() {
            for id in std::mem::take(&mut state.tabs[tab].stack) {
                Self::close(state, core, id, out);
            }
            reopened.push(tab);
        }
        for tab in reopened {
            let name = state.tabs[tab].id.clone();
            let Some((_, route)) = self.roots.iter().find(|(root, _)| *root == name) else {
                continue;
            };
            if let Ok(id) = self.open(state, core, route.clone(), false, out) {
                state.tabs[tab].stack = vec![id];
            }
        }
        state.nav_revision += 1;
        out.navigation = Some(Self::navigation(state));
    }

    /// Services hear each opened route. Announcements reach all screens,
    /// including the services that can open another route in the same update.
    fn settle(&self, state: &mut State, core: &dyn ScreenCtx, out: &mut wire::ScreenUpdate) {
        for _ in 0..SETTLE_ROUNDS {
            self.follow_foreground(state, core, out);
            if state.announced.is_empty() && state.opened.is_empty() {
                return;
            }
            for topic in std::mem::take(&mut state.announced) {
                Self::broadcast(
                    state,
                    core,
                    |_| {
                        Some(wire::ScreenEvent {
                            kind: Some(wire::screen_event::Kind::Announced(wire::Announced {
                                topic: topic.clone(),
                            })),
                        })
                    },
                    out,
                );
            }
            for screen in std::mem::take(&mut state.opened) {
                Self::broadcast(
                    state,
                    core,
                    |instance| {
                        instance.service.then(|| wire::ScreenEvent {
                            kind: Some(wire::screen_event::Kind::ScreenOpened(
                                wire::ScreenOpened {
                                    screen: screen.clone(),
                                },
                            )),
                        })
                    },
                    out,
                );
            }
        }
    }

    fn empty(update: &wire::ScreenUpdate) -> bool {
        update.navigation.is_none()
            && update.views.is_empty()
            && update.effects.is_empty()
            && update.closed.is_empty()
    }
}

impl ScreenHost for Runtime {
    fn call(
        &self,
        core: &dyn ScreenCtx,
        request: &wire::ScreenRequest,
    ) -> Result<wire::ScreenResponse> {
        use wire::screen_request::Kind as K;
        let mut state = self.lock();
        let mut out = wire::ScreenUpdate::default();
        self.start(&mut state, core, &mut out)?;
        match request
            .kind
            .as_ref()
            .ok_or_else(|| Self::bad("an empty screen request"))?
        {
            K::Nav(nav) => self.navigate(&mut state, core, nav, &mut out)?,
            K::Send(send) => {
                let event = send
                    .event
                    .clone()
                    .ok_or_else(|| Self::bad("an instance event without an event"))?;
                if state.instances.contains_key(&send.instance) {
                    Self::dispatch(&mut state, core, send.instance, event, &mut out);
                } else {
                    // A shell effect can finish after navigation closed its screen.
                    // Instance numbers are never reused.
                    let answered = match event.kind {
                        Some(wire::screen_event::Kind::EffectResult(result))
                            if send.instance == 0 =>
                        {
                            state
                                .runtime_owned_clipboard_clears
                                .remove(&result.effect_id)
                        }
                        Some(wire::screen_event::Kind::EffectResult(result)) => {
                            send.instance < state.next_instance
                                && (1..state.next_effect).contains(&result.effect_id)
                        }
                        _ => false,
                    };
                    if !answered {
                        return Err(Self::bad(format!(
                            "screen instance {} is not open",
                            send.instance
                        )));
                    }
                }
            }
            K::Snapshot(_) => {
                out.navigation = Some(Self::navigation(&state));
                out.views = state
                    .instances
                    .values()
                    .filter(|i| !i.service)
                    .map(|i| i.view.clone())
                    .collect();
            }
            K::Environment(environment) => {
                state.env = Environment {
                    locale: Locale::from_tag(&environment.locale),
                    zone: if environment.zone.is_empty() {
                        "UTC".to_owned()
                    } else {
                        environment.zone.clone()
                    },
                    region: region_of(&environment.locale),
                    platform: environment.platform.clone(),
                    library_deletes: environment.library_deletes,
                    hour_cycle_12: environment.hour_cycle_12,
                    units: None,
                    show_details: true,
                };
                // The band's words follow the locale.
                if state.band.is_some() {
                    state.nav_revision += 1;
                    out.navigation = Some(Self::navigation(&state));
                }
                Self::broadcast(
                    &mut state,
                    core,
                    |_| {
                        Some(wire::ScreenEvent {
                            kind: Some(wire::screen_event::Kind::EnvironmentChanged(
                                wire::EnvironmentChanged {},
                            )),
                        })
                    },
                    &mut out,
                );
            }
            // A FACT THE SHELL REPORTS (the link, a granted window, the vaults
            // held, an upload the OS finished): every open screen and service
            // hears it; the pass scheduler is the one that acts.
            K::ShellFact(fact) => {
                let fact = fact.clone();
                Self::broadcast(
                    &mut state,
                    core,
                    |_| {
                        Some(wire::ScreenEvent {
                            kind: Some(wire::screen_event::Kind::ShellFact(fact.clone())),
                        })
                    },
                    &mut out,
                );
            }
            // THE APP LEFT OR CAME BACK: every open screen hears it (a Locker
            // relocks the instant it leaves the foreground).
            K::Lifecycle(lifecycle) => {
                let lifecycle = *lifecycle;
                Self::broadcast(
                    &mut state,
                    core,
                    |_| {
                        Some(wire::ScreenEvent {
                            kind: Some(wire::screen_event::Kind::Lifecycle(lifecycle)),
                        })
                    },
                    &mut out,
                );
            }
            // THE OPERATING SYSTEM WANTS ITS MEMORY BACK: the shelf's service
            // rests every vault but the one in front.
            K::MemoryWarning(_) => Self::broadcast(
                &mut state,
                core,
                |_| {
                    Some(wire::ScreenEvent {
                        kind: Some(wire::screen_event::Kind::MemoryWarning(
                            wire::MemoryWarning {},
                        )),
                    })
                },
                &mut out,
            ),
        }
        self.settle(&mut state, core, &mut out);
        // The first call also carries the opened roots, so a snapshot is not a
        // second round trip: `start` filled `out` already.
        if out.navigation.is_none() && !out.views.is_empty() && state.nav_revision == 1 {
            out.navigation = Some(Self::navigation(&state));
        }
        Ok(wire::ScreenResponse { update: Some(out) })
    }

    fn changed(&self, core: &dyn ScreenCtx, tables: &[String]) {
        let mut state = self.lock();
        let mut out = wire::ScreenUpdate::default();
        // A SHELF THAT CHANGED THE VAULT IN FRONT is followed before anything
        // hears the table: the screens about to be closed are not re-rendered.
        self.follow_foreground(&mut state, core, &mut out);
        Self::broadcast(
            &mut state,
            core,
            |instance| {
                // A SERVICE HEARS EVERY COMMIT: it asks for no table, it is the
                // thing that reacts to the vault having moved (the pass
                // scheduler). A screen hears the tables it read.
                let hit: Vec<String> = tables
                    .iter()
                    .filter(|table| instance.service || instance.tables.contains(*table))
                    .cloned()
                    .collect();
                (!hit.is_empty()).then_some(wire::ScreenEvent {
                    kind: Some(wire::screen_event::Kind::DataChanged(wire::DataChanged {
                        tables: hit,
                    })),
                })
            },
            &mut out,
        );
        self.settle(&mut state, core, &mut out);
        if !Self::empty(&out) {
            core.push(out);
        }
    }

    fn assist(&self, core: &dyn ScreenCtx, event: &wire::AssistEvent) {
        let mut state = self.lock();
        let mut out = wire::ScreenUpdate::default();
        let ids: Vec<u64> = state
            .instances
            .iter()
            .filter(|(_, instance)| instance.screen.hears_assist())
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            Self::dispatch(
                &mut state,
                core,
                id,
                wire::ScreenEvent {
                    kind: Some(wire::screen_event::Kind::Assist(event.clone())),
                },
                &mut out,
            );
        }
        if !Self::empty(&out) {
            core.push(out);
        }
    }

    fn job_done(&self, core: &dyn ScreenCtx, job: u64, bytes: Vec<u8>) {
        let mut state = self.lock();
        let Some((id, tag)) = state.jobs.remove(&job) else {
            return;
        };
        let mut out = wire::ScreenUpdate::default();
        Self::dispatch(
            &mut state,
            core,
            id,
            wire::ScreenEvent {
                kind: Some(wire::screen_event::Kind::OffThreadDone(
                    wire::OffThreadDone { tag, bytes },
                )),
            },
            &mut out,
        );
        self.settle(&mut state, core, &mut out);
        if !Self::empty(&out) {
            core.push(out);
        }
    }

    fn wake(&self, core: &dyn ScreenCtx) {
        let mut state = self.lock();
        let now = Instant::now();
        let due: Vec<(u64, String)> = state
            .timers
            .iter()
            .filter(|(_, deadline)| **deadline <= now)
            .map(|(key, _)| key.clone())
            .collect();
        let mut out = wire::ScreenUpdate::default();
        for (id, name) in due {
            state.timers.remove(&(id, name.clone()));
            Self::dispatch(
                &mut state,
                core,
                id,
                wire::ScreenEvent {
                    kind: Some(wire::screen_event::Kind::TimerFired(wire::TimerFired {
                        timer: name,
                    })),
                },
                &mut out,
            );
        }
        self.settle(&mut state, core, &mut out);
        if !Self::empty(&out) {
            core.push(out);
        }
    }
}

/// The region of a BCP 47 or POSIX locale tag (`en-US`, `en_US`, `zh-Hant-TW`):
/// its first two-letter alphabetic part after the language, upper-cased.
fn region_of(tag: &str) -> String {
    tag.split(['-', '_'])
        .skip(1)
        .find(|part| part.len() == 2 && part.chars().all(|c| c.is_ascii_alphabetic()))
        .map(str::to_ascii_uppercase)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_worker_answers_the_screen_without_registering_a_pending_job() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        struct Caller(Arc<AtomicBool>);
        impl Screen for Caller {
            fn update(&mut self, event: wire::ScreenEvent, ctx: &Ctx) -> Vec<wire::Effect> {
                match event.kind {
                    Some(wire::screen_event::Kind::Appeared(_)) => {
                        ctx.off_thread("job", |_| panic!("a closed core cannot admit work"));
                    }
                    Some(wire::screen_event::Kind::OffThreadDone(done)) => {
                        let called =
                            wire::VaultCalled::decode(done.bytes.as_slice()).expect("refusal");
                        assert_eq!(done.tag, "job");
                        assert_eq!(called.error, Some(CoreError::Closed.to_wire()));
                        self.0.store(true, Ordering::Relaxed);
                    }
                    _ => {}
                }
                Vec::new()
            }

            fn view(&self, _: &Ctx) -> wire::ViewState {
                wire::ViewState::default()
            }
        }

        let root = tempfile::tempdir().expect("tempdir");
        let core =
            centraid_core::Core::open(centraid_core::CoreConfig::new(root.path().join("vault.db")))
                .expect("core");
        core.close();
        let answered = Arc::new(AtomicBool::new(false));
        let answer = Arc::clone(&answered);
        let registry = Registry::default().with("caller", move |_| {
            Some(Box::new(Caller(Arc::clone(&answer))))
        });
        let runtime = Runtime::new(registry, Vec::new());
        let mut state = runtime.lock();
        runtime
            .open(
                &mut state,
                &*core,
                wire::Route {
                    screen: "caller".to_owned(),
                    ..Default::default()
                },
                true,
                &mut wire::ScreenUpdate::default(),
            )
            .expect("screen");
        assert!(answered.load(Ordering::Relaxed));
        assert!(state.jobs.is_empty());
    }

    #[test]
    fn a_region_is_the_two_letters_after_the_language() {
        assert_eq!(region_of("en-US"), "US");
        assert_eq!(region_of("en_us"), "US");
        assert_eq!(region_of("zh-Hant-TW"), "TW");
        assert_eq!(region_of("en"), "");
        assert_eq!(region_of(""), "");
    }
}
