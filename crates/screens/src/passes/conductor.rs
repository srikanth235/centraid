use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use centraid_api_proto::core_v1 as wire;
use centraid_core::phone::drive;

use super::conditions::{Conditions, Link, Reason};
use super::rule::Rules;
use crate::strings::{self, Locale};

pub const FOREGROUND_DEADLINE_MS: u64 = 0;
pub const DEBOUNCE: Duration = Duration::from_millis(1_500);
pub const MAX_STALENESS: Duration = Duration::from_secs(10);
pub const MIN_ROUND_MS: u64 = 2_000;
pub const BACKGROUND_GRACE_MS: u64 = 20_000;
pub const BACKGROUND_WINDOW: &str = "entered-background";
/// What an unanswered count of the OS's unfinished tasks is read as: full, so nothing is enqueued
/// on a guess.
pub const UNKNOWN_PENDING: u32 = u32::MAX;
/// The services a wake reaches (see [`Conductor::wake`]): the pass service takes
/// what the screens asked, and the vault service tells Home the line moved.
const WAKES: [&str; 2] = [super::service::NAME, crate::vault::service::NAME];
/// How many asked doors [`Conductor::take_issued`] keeps.
const ISSUED_KEPT: usize = 64;

/// One vault the phone holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
    pub vault_id: String,
    /// Open (not resting) and not frozen: the core can be asked for a pass.
    pub drainable: bool,
}

/// Where the held vaults come from when the shell has not said: the Rust shelf
/// implements this.
pub trait Holdings: Send + Sync {
    /// Every vault this device holds, foreground first.
    fn held(&self) -> Vec<Held>;

    /// The core of one held vault, when the shelf has it open; `None` runs the
    /// call on the core the screens run on.
    fn core(&self, _vault_id: &str) -> Option<centraid_core::Handle> {
        None
    }
}

/// Why a pass stopped (`DrainStop`), plus the one refusal that is an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stopped {
    /// The spool is empty.
    Empty,
    /// The window ran out. The next one resumes where this stopped.
    Deadline,
    /// No gateway answered. Nothing was lost; nothing was sent.
    Unreachable,
    /// The machine that answered is not the gateway this phone pinned.
    Untrusted,
    /// The gateway answered and refused a write for its own reason (disk full,
    /// quota): the member's backup device has to make room, so this is not
    /// `Unreachable`'s "try again later".
    Refused,
    /// A gateway refused this phone's writes: the vault was restored onto
    /// another phone. The vault is frozen read-only; nothing is deleted.
    Moved,
}

/// What a `drain` answered. **Every time here is the GATEWAY's clock**
/// ([`Answer::acked_at_ms`]), which is what lets a line say "backed up" at all.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    pub pending_bytes: u64,
    pub stopped: Stopped,
    pub acked_at_ms: Option<i64>,
    pub confirmed_parts: u32,
    pub waiting_bytes_parts: u32,
    pub need_bytes: Vec<wire::NeedBytes>,
    pub restore_more: bool,
    /// Photos are still coming back and this pass did not go on with them.
    pub restore_waiting: bool,
    /// How long until a gateway that did not answer is tried again; 0 when none is.
    pub retry_after_ms: u64,
    pub classes: Vec<wire::ClassStatus>,
    /// When the gateway says the vault moved; set only with [`Stopped::Moved`].
    pub moved_at_ms: Option<i64>,
}

impl Answer {
    /// Whether this pass left the spool empty.
    #[must_use]
    pub fn drained(&self) -> bool {
        self.stopped == Stopped::Empty && !self.restore_more
    }

    fn streamable(&self) -> impl Iterator<Item = &wire::NeedBytes> {
        self.need_bytes.iter().filter(|need| {
            self.stopped == Stopped::Empty
                || (!need.source_key.is_empty()
                    && !matches!(self.stopped, Stopped::Deadline | Stopped::Moved))
        })
    }
}

/// What the core said to a `drain`, before the conductor reads it.
#[derive(Clone, Debug, PartialEq)]
pub enum Drained {
    /// The core answered.
    Response(wire::DrainResponse),
    /// The core refused with `VAULT_MOVED`: another phone claimed the vault.
    /// The one refusal that is an answer.
    Moved { at_ms: i64 },
    /// No gateway is paired and nothing waits to be read in.
    Unpaired,
    /// There was no core to ask, or it refused the pass outright (including
    /// "a drain is already running"). Not a sentence a member reads.
    Unavailable,
}

impl Drained {
    /// Read a door's answer. A refusal other than `VAULT_MOVED` and "no gateway is paired" is
    /// [`Self::Unavailable`].
    #[must_use]
    pub fn of(call: Result<wire::Response, wire::Error>) -> Self {
        match call {
            Ok(wire::Response {
                kind: Some(wire::response::Kind::Drain(response)),
            }) => Self::Response(response),
            Ok(_) => Self::Unavailable,
            Err(error) if error.code == wire::ErrorCode::VaultMoved as i32 => Self::Moved {
                at_ms: error.moved.map_or(0, |moved| moved.moved_at_ms),
            },
            Err(error) if error.code == wire::ErrorCode::NoVault as i32 => Self::Unpaired,
            Err(_) => Self::Unavailable,
        }
    }

    fn pass(&self) -> Pass {
        match self {
            Self::Response(response) => {
                let stopped = match wire::DrainStop::try_from(response.stopped) {
                    Ok(wire::DrainStop::Empty) => Stopped::Empty,
                    Ok(wire::DrainStop::Deadline) => Stopped::Deadline,
                    Ok(wire::DrainStop::Untrusted) => Stopped::Untrusted,
                    // "Update your gateway" is a refusal the member acts on, not a wait.
                    Ok(wire::DrainStop::Refused | wire::DrainStop::TooOld) => Stopped::Refused,
                    // UNSPECIFIED IS READ AS UNREACHABLE, DELIBERATELY: the
                    // safe reading of "I do not know why it stopped" leaves
                    // the claim behind rather than ahead.
                    Ok(wire::DrainStop::Unreachable | wire::DrainStop::Unspecified) | Err(_) => {
                        Stopped::Unreachable
                    }
                };
                Pass::Ran(Answer {
                    pending_bytes: response.pending_bytes,
                    stopped,
                    acked_at_ms: response.acked_at_ms,
                    confirmed_parts: response.confirmed_parts,
                    waiting_bytes_parts: response.waiting_bytes_parts,
                    // A HASH OF THE WRONG LENGTH IS DROPPED, never streamed against:
                    // the stage must hash to the BLAKE3 of the whole plaintext.
                    need_bytes: response
                        .need_bytes
                        .iter()
                        .filter(|need| {
                            need.content_hash.len() == 32
                                || (need.content_hash.is_empty()
                                    && !need.source_key.is_empty()
                                    && !need.os_ref.is_empty())
                        })
                        .cloned()
                        .collect(),
                    restore_more: response.restore_more,
                    restore_waiting: response.restore_waiting,
                    retry_after_ms: response.retry_after_ms,
                    classes: response.classes.clone(),
                    moved_at_ms: None,
                })
            }
            Self::Moved { at_ms } => Pass::Ran(Answer {
                pending_bytes: 0,
                stopped: Stopped::Moved,
                acked_at_ms: None,
                confirmed_parts: 0,
                waiting_bytes_parts: 0,
                need_bytes: Vec::new(),
                restore_more: false,
                restore_waiting: false,
                retry_after_ms: 0,
                classes: Vec::new(),
                moved_at_ms: Some(*at_ms),
            }),
            Self::Unpaired => Pass::Unpaired,
            Self::Unavailable => Pass::Unavailable,
        }
    }
}

/// What one vault's pass did.
#[derive(Clone, Debug, PartialEq)]
pub enum Pass {
    /// The core answered; [`Answer`] is the whole of what happened.
    Ran(Answer),
    /// A pass was already running. Nothing was sent and nothing is queued.
    Busy,
    /// No gateway is paired, so there is nowhere to send anything.
    Unpaired,
    /// No core to ask, or it refused the pass outright.
    Unavailable,
}

/// What one vault's run did, and why it ran.
#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    pub vault_id: String,
    pub pass: Pass,
    pub reason: Reason,
}

/// Whether every vault's pass ran and left its spool empty: what a background
/// task reports. A run with nothing to send drained.
#[must_use]
pub fn all_drained(outcomes: &[Outcome]) -> bool {
    outcomes
        .iter()
        .all(|outcome| matches!(&outcome.pass, Pass::Ran(answer) if answer.drained()))
}

/// What the OS said about the windows it was asked to keep.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Registration {
    /// The short, no-charger window was taken.
    pub short: bool,
    /// The long window that waits for the charger was taken.
    pub long: bool,
}

impl Registration {
    #[must_use]
    pub fn registered(self) -> bool {
        self.short || self.long
    }

    /// The platform's verdict in words a member can read. **Observable rather
    /// than assumed**: "Background App Refresh is off" is a sentence a member
    /// reads rather than a silent absence of passes. Which one was refused is
    /// what a member is owed: a phone that will prepare and seal but not settle
    /// early, or the reverse, is a different product to use.
    #[must_use]
    pub fn sentence(self, locale: Locale, platform: &str) -> String {
        match (self.short, self.long) {
            (true, true) => strings::passes::background_both(locale),
            (false, true) => strings::passes::background_long_only(locale),
            (true, false) => strings::passes::background_short_only(locale),
            (false, false) if platform == "android" => {
                strings::passes::background_none_android(locale)
            }
            (false, false) => strings::passes::background_none_ios(locale),
        }
    }
}

/// What the conductor knows, for the screens that draw it. **Facts, not
/// strings**: the Backup screen words them.
#[derive(Clone, Debug, PartialEq)]
pub struct Facts {
    /// A "Back up now" run is in progress.
    pub backing_up: bool,
    /// Any run is in progress.
    pub running: bool,
    /// The vaults a pass is in flight on.
    pub busy: BTreeSet<String>,
    /// What the pass in flight on each vault was asked (its deadline, rule and link).
    pub in_flight: BTreeMap<String, wire::DrainRequest>,
    /// Each vault's last pass, in this process.
    pub last: BTreeMap<String, Pass>,
    /// The vaults whose last answer was `MOVED`: the shelf freezes them.
    pub moved: BTreeSet<String>,
    /// What the OS said to the last request for windows; none before one.
    pub registration: Option<Registration>,
    /// The platform's last reading of the radio and the charger.
    pub link: Link,
}

/// Work the pass service performs for the conductor.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// One `drain` on `vault`, then [`Conductor::drained`].
    Drain {
        vault: String,
        request: wire::DrainRequest,
    },
    FlushRecords {
        vault: String,
        request: wire::DrainRequest,
    },
    /// Stream these items from the OS library into `vault`, then
    /// [`Conductor::streamed`] with how many landed.
    Stream {
        vault: String,
        needs: Vec<wire::NeedBytes>,
    },
    /// Keep the standing windows scheduled under the rule now held.
    Schedule,
    /// One more window soon, for what the pass that runs on leaving the app left.
    Nudge,
    /// The member's check, then [`Conductor::check_ended`].
    Check {
        request: wire::CheckBackupRequest,
    },
    /// The long run behind "Back up now" starts or ends.
    LongRun(bool),
    /// The pass a window started has ended.
    WindowDone {
        window: String,
        drained: bool,
    },
    /// Start (or restart) a timer; its name comes back as [`Conductor::timer`].
    Timer {
        name: String,
        after: Duration,
    },
    CancelTimer {
        name: String,
    },
    /// The facts moved: wake the services ([`Conductor::wake`]).
    Changed,
}

#[derive(Debug)]
enum Stage {
    /// About to take the vault's turn.
    Start,
    Records,
    /// A pass is in flight.
    Draining,
    /// Waiting for the stream lane / the OS library.
    Streaming,
    /// Standing aside for the member's check; it goes on when that is over.
    Aside,
}

#[derive(Debug)]
struct Cur {
    vault: String,
    started: u64,
    recent_asks: VecDeque<BTreeSet<(Vec<u8>, String, String)>>,
    stage: Stage,
    /// The latest outcome of this vault's run: the one that is reported.
    outcome: Option<Pass>,
    /// The network its latest request was made under.
    link: Link,
}

#[derive(Debug)]
struct Run {
    reason: Reason,
    deadline_ms: u64,
    window: Option<String>,
    vaults: Vec<String>,
    at: usize,
    each: u64,
    cur: Option<Cur>,
    outcomes: Vec<Outcome>,
    nudged: bool,
}

struct Inner {
    clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    debounce: Duration,
    holdings: Option<Arc<dyn Holdings>>,
    held: Option<Vec<Held>>,
    rules: Rules,
    link: Link,
    next_run: u64,
    runs: BTreeMap<u64, Run>,
    busy: BTreeSet<String>,
    last: BTreeMap<String, Pass>,
    moved: BTreeSet<String>,
    registration: Option<Registration>,
    last_commit: Option<u64>,
    dirty_since: Option<u64>,
    last_link: Option<u64>,
    link_armed: bool,
    /// The network changed since the last pass that a change of the link started.
    link_moved: bool,
    streaming: Option<u64>,
    stream_queue: VecDeque<u64>,
    inbox: VecDeque<wire::pass_asked::Ask>,
    /// The member's check is running: no pass and no stream starts.
    checking: bool,
    /// A run was cut short for the check, so one starts when it is over.
    owed: bool,
    /// The pass in flight on each vault and what it was asked.
    in_flight: BTreeMap<String, wire::DrainRequest>,
    /// The last doors asked of the core, newest last, for diagnostics and tests.
    issued: VecDeque<(String, wire::Request)>,
}

/// The pass conductor. Cheap to clone: every clone is the same state, so the
/// pass service and the Backup screen drive and read one object.
#[derive(Clone)]
pub struct Conductor {
    inner: Arc<Mutex<Inner>>,
}

impl Default for Conductor {
    fn default() -> Self {
        let origin = Instant::now();
        Self::with_clock(DEBOUNCE, move || {
            u64::try_from(origin.elapsed().as_millis()).unwrap_or(u64::MAX)
        })
    }
}

impl std::fmt::Debug for Conductor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Conductor({:?})", self.facts())
    }
}

impl Conductor {
    /// A conductor on a monotonic millisecond clock. **Never a backup claim**:
    /// it times the debounces and round budgets only.
    pub fn with_clock(debounce: Duration, clock: impl Fn() -> u64 + Send + Sync + 'static) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner {
                clock: Arc::new(clock),
                debounce,
                holdings: None,
                held: None,
                rules: Rules::default(),
                link: Link::UNKNOWN,
                next_run: 1,
                runs: BTreeMap::new(),
                busy: BTreeSet::new(),
                last: BTreeMap::new(),
                moved: BTreeSet::new(),
                registration: None,
                last_commit: None,
                dirty_since: None,
                last_link: None,
                link_armed: false,
                link_moved: false,
                streaming: None,
                stream_queue: VecDeque::new(),
                inbox: VecDeque::new(),
                checking: false,
                owed: false,
                in_flight: BTreeMap::new(),
                issued: VecDeque::new(),
            })),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // ---- what the service tells it --------------------------------------------

    /// The pass on `vault` was asked with `request`.
    /// What the screens asked since the service last looked.
    pub(crate) fn take_asks(&self) -> Vec<wire::pass_asked::Ask> {
        self.lock().inbox.drain(..).collect()
    }

    pub(crate) fn record_pass(&self, vault: &str, request: &wire::DrainRequest) {
        self.lock().in_flight.insert(vault.to_owned(), *request);
    }

    /// A door was asked of the core under `tag`.
    pub(crate) fn record_call(&self, tag: &str, request: &centraid_core::screens::VaultRequest) {
        let mut inner = self.lock();
        inner
            .issued
            .push_back((tag.to_owned(), request.clone().into_request()));
        while inner.issued.len() > ISSUED_KEPT {
            inner.issued.pop_front();
        }
    }

    /// The core of `vault`, when the shelf has one.
    pub(crate) fn core_of(&self, vault: &str) -> Option<centraid_core::Handle> {
        let holdings = self.lock().holdings.clone()?;
        holdings.core(vault)
    }

    /// The doors asked of the core since this was last called, oldest first.
    /// For diagnostics and tests: production never reads it, and it keeps only
    /// the last [`ISSUED_KEPT`].
    #[must_use]
    pub fn take_issued(&self) -> Vec<(String, wire::Request)> {
        self.lock().issued.drain(..).collect()
    }

    /// How long a commit or a link change is held back by the debounce.
    pub fn set_debounce(&self, debounce: Duration) {
        self.lock().debounce = debounce;
    }

    /// Read the debounce's time from `clock` (monotonic milliseconds) from now on. A test that
    /// asserts on "inside the window" and "the window ended" moves its own clock rather than
    /// depending on how fast the machine runs; it changes no rule.
    pub fn set_clock(&self, clock: impl Fn() -> u64 + Send + Sync + 'static) {
        self.lock().clock = Arc::new(clock);
    }

    /// Where the held vaults come from (the Rust shelf).
    pub fn use_holdings(&self, holdings: Arc<dyn Holdings>) {
        self.lock().holdings = Some(holdings);
    }

    /// The shell said which vaults the phone holds.
    pub fn set_held(&self, held: Vec<Held>) {
        self.lock().held = Some(held);
    }

    /// The rule and "Include videos" as the device store holds them now. Read
    /// before EVERY pass and never cached across passes.
    pub fn set_rules(&self, rules: Rules) {
        self.lock().rules = rules;
    }

    /// What the OS said to a request for windows.
    pub fn set_registration(&self, registration: Registration) -> Vec<Action> {
        self.lock().registration = Some(registration);
        vec![Action::Changed]
    }

    /// A screen asks for something of the pass service ("Back up now", a rule
    /// that changed, a finished restore) and wakes it. The service does it on
    /// its next turn: a screen cannot perform the pass's effects, and the
    /// service owns the answers.
    pub fn ask(&self, ctx: &crate::screen::Ctx, ask: wire::pass_asked::Ask) {
        self.lock().inbox.push_back(ask);
        Self::wake(ctx);
    }

    /// Tell the services that something the conductor holds moved, as
    /// `Signalled`. A screen is never woken by its own post, so the pass service
    /// waking the services wakes only the other one.
    pub(crate) fn wake(ctx: &crate::screen::Ctx) {
        for name in WAKES {
            ctx.post(
                name,
                wire::ScreenEvent {
                    kind: Some(wire::screen_event::Kind::Signalled(wire::Signalled {})),
                },
            );
        }
    }

    /// Whether `ask` is waiting for the service's next turn.
    #[must_use]
    pub fn is_asked(&self, ask: wire::pass_asked::Ask) -> bool {
        self.lock().inbox.contains(&ask)
    }

    // ---- what the screens read -------------------------------------------------

    /// Whether a "Back up now" is going: asked and not yet taken by the service, or running. The
    /// Backup screen draws "Backing up" from this, and stops drawing it when it turns false.
    #[must_use]
    pub fn back_up_now_going(&self) -> bool {
        let inner = self.lock();
        inner.inbox.contains(&wire::pass_asked::Ask::BackUpNow)
            || inner
                .runs
                .values()
                .any(|run| run.reason == Reason::BackUpNow)
    }

    /// Whether the member's check is going: asked and not yet taken by the service, or running.
    #[must_use]
    pub fn check_going(&self) -> bool {
        let inner = self.lock();
        inner.checking || inner.inbox.contains(&wire::pass_asked::Ask::Check)
    }

    #[must_use]
    pub fn facts(&self) -> Facts {
        let inner = self.lock();
        Facts {
            backing_up: inner
                .runs
                .values()
                .any(|run| run.reason == Reason::BackUpNow),
            running: !inner.runs.is_empty(),
            busy: inner.busy.clone(),
            in_flight: inner.in_flight.clone(),
            last: inner.last.clone(),
            moved: inner.moved.clone(),
            registration: inner.registration,
            link: inner.link,
        }
    }

    /// The shelf froze `vault` (or it was forgotten): the conductor forgets
    /// that it moved.
    pub fn forget(&self, vault: &str) {
        let mut inner = self.lock();
        inner.moved.remove(vault);
        inner.last.remove(vault);
    }

    // ---- triggers ---------------------------------------------------------------

    /// Run one pass over every held vault. `deadline_ms` `0` is "no deadline".
    /// A "Back up now" while one runs JOINS it, so the member's two taps are
    /// one backup.
    #[must_use]
    pub fn trigger(&self, reason: Reason, deadline_ms: u64) -> Vec<Action> {
        self.trigger_in(reason, deadline_ms, None)
    }

    /// A background window the OS granted, with its own budget; the shell is
    /// told when the pass ends ([`Action::WindowDone`]).
    #[must_use]
    pub fn window_granted(&self, window: &str, deadline_ms: u64) -> Vec<Action> {
        self.trigger_in(Reason::Scheduled, deadline_ms, Some(window.to_owned()))
    }

    /// The app left the screen, with the platform's grace. Forces a snapshot; while another pass
    /// runs, only the records go. What is left when this ends, or when the grace does, is what the
    /// one-off window is asked for ([`Action::Nudge`]), once.
    #[must_use]
    pub fn entered_background(&self) -> Vec<Action> {
        let mut out = self.trigger_in(
            Reason::EnteredBackground,
            BACKGROUND_GRACE_MS,
            Some(BACKGROUND_WINDOW.to_owned()),
        );
        // A BGTaskRequest IS ONE-SHOT: leaving the app is what arms the night.
        out.push(Action::Schedule);
        if self.lock().leaving() {
            out.push(Action::Timer {
                name: LEAVING_TIMER.to_owned(),
                after: Duration::from_millis(BACKGROUND_GRACE_MS),
            });
        }
        out
    }

    fn trigger_in(&self, reason: Reason, deadline_ms: u64, window: Option<String>) -> Vec<Action> {
        let mut inner = self.lock();
        let mut out = Vec::new();
        if reason == Reason::BackUpNow
            && inner
                .runs
                .values()
                .any(|run| run.reason == Reason::BackUpNow)
        {
            return out;
        }
        if reason.wants_snapshot() && inner.dirty_since.take().is_some() {
            inner.last_commit = None;
            out.push(Action::CancelTimer {
                name: COMMIT_TIMER.to_owned(),
            });
            out.push(Action::CancelTimer {
                name: MAX_STALENESS_TIMER.to_owned(),
            });
        }
        let id = inner.next_run;
        inner.next_run += 1;
        inner.runs.insert(
            id,
            Run {
                reason,
                deadline_ms,
                window,
                vaults: Vec::new(),
                at: 0,
                each: 0,
                cur: None,
                outcomes: Vec::new(),
                nudged: false,
            },
        );
        if reason == Reason::BackUpNow {
            out.push(Action::LongRun(true));
        }
        out.push(Action::Changed);
        inner.begin(id, &mut out);
        out
    }

    /// The member's check starts. The pass that runs stands aside and nothing new starts, so the
    /// check reads a backup that holds still.
    #[must_use]
    pub fn start_check(&self) -> Vec<Action> {
        let mut inner = self.lock();
        if inner.checking {
            return Vec::new();
        }
        inner.checking = true;
        let request = inner.conditions().check_request();
        vec![Action::Check { request }, Action::Changed]
    }

    /// The check is over, however it ended: what stood aside goes on.
    #[must_use]
    pub fn check_ended(&self) -> Vec<Action> {
        let mut inner = self.lock();
        inner.checking = false;
        let mut out = vec![Action::Changed];
        let aside: Vec<u64> = inner
            .runs
            .iter_mut()
            .filter_map(|(id, run)| {
                let cur = run.cur.as_mut()?;
                matches!(cur.stage, Stage::Aside).then(|| {
                    cur.stage = Stage::Start;
                    *id
                })
            })
            .collect();
        let resumed = !aside.is_empty();
        for id in aside {
            inner.advance(id, &mut out);
        }
        inner.pump_stream(&mut out);
        if std::mem::take(&mut inner.owed) && !resumed {
            drop(inner);
            out.extend(self.trigger(Reason::Retry, FOREGROUND_DEADLINE_MS));
        }
        out
    }

    #[must_use]
    pub fn commit_landed(&self) -> Vec<Action> {
        let mut inner = self.lock();
        let now = inner.now();
        let first = inner.dirty_since.is_none();
        inner.dirty_since.get_or_insert(now);
        inner.last_commit = Some(now);
        let debounce = inner.debounce;
        if debounce.is_zero() {
            inner.dirty_since = None;
            inner.last_commit = None;
            drop(inner);
            return self.trigger(Reason::AfterCommit, FOREGROUND_DEADLINE_MS);
        }
        let mut actions = vec![Action::Timer {
            name: COMMIT_TIMER.to_owned(),
            after: debounce,
        }];
        if first {
            actions.push(Action::Timer {
                name: MAX_STALENESS_TIMER.to_owned(),
                after: MAX_STALENESS,
            });
        }
        actions
    }

    /// The radio moved. Only a link that is UP is worth a pass, and a link that
    /// flaps runs at most one per debounce, on its own clock, so a commit a
    /// moment ago does not swallow the move from cellular to Wi-Fi.
    #[must_use]
    pub fn link_changed(&self, fact: &wire::LinkChanged) -> Vec<Action> {
        let mut inner = self.lock();
        let before = std::mem::replace(&mut inner.link, Link::of(fact));
        inner.link_moved |= !before.online || before.metered != inner.link.metered;
        let mut out = vec![Action::Changed];
        if !fact.online {
            return out;
        }
        let now = inner.now();
        let window = u64::try_from(inner.debounce.as_millis()).unwrap_or(u64::MAX);
        if let Some(last) = inner.last_link.filter(|last| now - last < window) {
            if !inner.link_armed {
                inner.link_armed = true;
                out.push(Action::Timer {
                    name: LINK_TIMER.to_owned(),
                    after: Duration::from_millis(window - (now - last)),
                });
            }
            return out;
        }
        inner.last_link = Some(now);
        let reason = inner.link_reason();
        drop(inner);
        out.extend(self.trigger(reason, FOREGROUND_DEADLINE_MS));
        out
    }

    /// A timer the conductor asked for elapsed.
    #[must_use]
    pub fn timer(&self, name: &str) -> Vec<Action> {
        let mut inner = self.lock();
        match name {
            COMMIT_TIMER => {
                if inner.dirty_since.is_none() {
                    return Vec::new();
                }
                let now = inner.now();
                let elapsed = now.saturating_sub(inner.last_commit.unwrap_or(now));
                let window = u64::try_from(inner.debounce.as_millis()).unwrap_or(u64::MAX);
                if elapsed < window {
                    return vec![Action::Timer {
                        name: COMMIT_TIMER.to_owned(),
                        after: Duration::from_millis(window - elapsed),
                    }];
                }
                inner.dirty_since = None;
                inner.last_commit = None;
                drop(inner);
                let mut actions = vec![Action::CancelTimer {
                    name: MAX_STALENESS_TIMER.to_owned(),
                }];
                actions.extend(self.trigger(Reason::AfterCommit, FOREGROUND_DEADLINE_MS));
                actions
            }
            MAX_STALENESS_TIMER => {
                if inner.dirty_since.take().is_none() {
                    return Vec::new();
                }
                inner.last_commit = None;
                drop(inner);
                let mut actions = vec![Action::CancelTimer {
                    name: COMMIT_TIMER.to_owned(),
                }];
                actions.extend(self.trigger(Reason::AfterCommit, FOREGROUND_DEADLINE_MS));
                actions
            }
            LINK_TIMER => {
                inner.link_armed = false;
                inner.last_link = Some(inner.now());
                let reason = inner.link_reason();
                drop(inner);
                self.trigger(reason, FOREGROUND_DEADLINE_MS)
            }
            // The OS may stop the app before this pass ends, and then nothing could ask.
            LEAVING_TIMER => {
                let mut left = false;
                for run in inner.runs.values_mut() {
                    left |= run.leaving() && !std::mem::replace(&mut run.nudged, true);
                }
                if left {
                    vec![Action::Nudge]
                } else {
                    Vec::new()
                }
            }
            RESTORE_TIMER | REACH_TIMER => {
                drop(inner);
                self.trigger(Reason::Retry, FOREGROUND_DEADLINE_MS)
            }
            _ => Vec::new(),
        }
    }

    /// A pass finished on `vault`.
    #[must_use]
    pub fn drained(&self, vault: &str, drained: &Drained) -> Vec<Action> {
        let mut inner = self.lock();
        let mut out = Vec::new();
        inner.busy.remove(vault);
        inner.in_flight.remove(vault);
        // THE NEXT WINDOW IS ASKED FOR ON EVERY PATH.
        out.push(Action::Schedule);
        let Some(id) = inner.runs.iter().find_map(|(id, run)| {
            run.cur
                .as_ref()
                .is_some_and(|cur| cur.vault == vault && matches!(cur.stage, Stage::Draining))
                .then_some(*id)
        }) else {
            return out;
        };
        let pass = drained.pass();
        if inner.checking && !matches!(drained, Drained::Moved { .. }) {
            inner.stand_aside(id, pass, &mut out);
        } else {
            inner.after_pass(id, pass, &mut out);
        }
        out
    }

    #[must_use]
    pub fn records_flushed(&self, vault: &str, drained: &Drained) -> Vec<Action> {
        let mut inner = self.lock();
        let mut out = vec![Action::Schedule];
        let Some(id) = inner.runs.iter().find_map(|(id, run)| {
            run.cur
                .as_ref()
                .is_some_and(|cur| cur.vault == vault && matches!(cur.stage, Stage::Records))
                .then_some(*id)
        }) else {
            return out;
        };
        inner.end_vault(id, drained.pass(), &mut out);
        inner.advance(id, &mut out);
        out
    }

    /// A native effect yielded or reached EOF. Byte progress permits the same request again.
    #[must_use]
    pub fn streamed(&self, _landed: u32, progressed_bytes: u64) -> Vec<Action> {
        let mut inner = self.lock();
        let mut out = Vec::new();
        let Some(id) = inner.streaming.take() else {
            return out;
        };
        if progressed_bytes > 0
            && let Some(cur) = inner.runs.get_mut(&id).and_then(|run| run.cur.as_mut())
        {
            cur.recent_asks.clear();
        }
        if inner.checking {
            let pass = inner.outcome_of(id);
            inner.stand_aside(id, pass, &mut out);
        } else {
            inner.next_round(id, &mut out);
        }
        inner.pump_stream(&mut out);
        out
    }

    /// The member changed the rule: a pass goes under it at once, and the windows are asked for
    /// again under the new constraints.
    #[must_use]
    pub fn rule_changed(&self) -> Vec<Action> {
        let mut out = self.trigger(Reason::RuleChanged, FOREGROUND_DEADLINE_MS);
        out.push(Action::Schedule);
        out
    }
}

pub(crate) const COMMIT_TIMER: &str = "commit";
pub(crate) const LINK_TIMER: &str = "link";
pub(crate) const RESTORE_TIMER: &str = "restore-retry";
pub(crate) const REACH_TIMER: &str = "reach-retry";
pub(crate) const LEAVING_TIMER: &str = "leaving";
/// How long photos that stopped coming back wait before the next pass tries them again.
pub(crate) const RESTORE_RETRY_MS: u64 = 60_000;
pub(crate) const MAX_STALENESS_TIMER: &str = "records-max-age";

impl Inner {
    fn now(&self) -> u64 {
        (self.clock)()
    }

    fn held(&self) -> Vec<Held> {
        if let Some(holdings) = &self.holdings {
            return holdings.held();
        }
        // BEFORE THE SHELL SAYS, the core the screens run on is the one vault.
        self.held.clone().unwrap_or_else(|| {
            vec![Held {
                vault_id: String::new(),
                drainable: true,
            }]
        })
    }

    /// The vault a pass drives: the first held one that can be drained. One vault per phone in v0
    /// (#1209, R1), so this is at most one.
    fn drainable(&self) -> Vec<String> {
        self.held()
            .into_iter()
            .filter(|held| held.drainable)
            .map(|held| held.vault_id)
            .take(1)
            .collect()
    }

    fn link_reason(&mut self) -> Reason {
        if std::mem::take(&mut self.link_moved) {
            Reason::Connectivity
        } else {
            Reason::Retry
        }
    }

    fn conditions(&self) -> Conditions {
        Conditions {
            rules: self.rules,
            link: self.link,
        }
    }

    /// The run reads the held list and divides its budget.
    fn begin(&mut self, id: u64, out: &mut Vec<Action>) {
        let vaults = self.drainable();
        let Some(run) = self.runs.get_mut(&id) else {
            return;
        };
        run.each = if run.deadline_ms == 0 {
            0
        } else {
            run.deadline_ms / vaults.len().max(1) as u64
        };
        run.vaults = vaults;
        self.advance(id, out);
    }

    /// Take the run as far as it goes without waiting on anything.
    fn advance(&mut self, id: u64, out: &mut Vec<Action>) {
        enum Step {
            Return,
            Again,
            Finish,
            EndBusy,
            FlushRecords(String, wire::DrainRequest),
            Drain(String, wire::DrainRequest),
        }
        loop {
            let now = self.now();
            let conditions = self.conditions();
            let step = {
                let Some(run) = self.runs.get_mut(&id) else {
                    return;
                };
                match run.cur.as_mut() {
                    None => match run.vaults.get(run.at).cloned() {
                        None => Step::Finish,
                        Some(vault) => {
                            run.cur = Some(Cur {
                                vault,
                                started: now,
                                recent_asks: VecDeque::new(),
                                stage: Stage::Start,
                                outcome: None,
                                link: conditions.link,
                            });
                            Step::Again
                        }
                    },
                    Some(cur) => match cur.stage {
                        Stage::Start => {
                            let vault = cur.vault.clone();
                            let timed = run.window.is_some();
                            if self.checking
                                && !timed
                                && (run.reason.asked() || !run.reason.wants_snapshot())
                            {
                                cur.stage = Stage::Aside;
                                Step::Return
                            } else if self.checking
                                || self.busy.contains(&vault)
                                || self.streaming.is_some()
                            {
                                self.owed |= self.checking;
                                if run.reason.wants_snapshot() || self.checking {
                                    cur.stage = Stage::Records;
                                    Step::FlushRecords(
                                        vault,
                                        conditions.request(run.each, run.reason),
                                    )
                                } else {
                                    Step::EndBusy
                                }
                            } else {
                                cur.stage = Stage::Draining;
                                Step::Drain(vault, conditions.request(run.each, run.reason))
                            }
                        }
                        Stage::Records | Stage::Draining | Stage::Streaming | Stage::Aside => {
                            Step::Return
                        }
                    },
                }
            };
            match step {
                Step::Return => return,
                Step::Again => {}
                Step::Finish => {
                    self.finish(id, out);
                    return;
                }
                Step::EndBusy => self.end_vault(id, Pass::Busy, out),
                Step::FlushRecords(vault, mut request) => {
                    request.records_only = true;
                    out.push(Action::FlushRecords { vault, request });
                    return;
                }
                Step::Drain(vault, request) => {
                    self.busy.insert(vault.clone());
                    out.push(Action::Drain { vault, request });
                    return;
                }
            }
        }
    }

    /// A pass answered inside run `id`.
    fn after_pass(&mut self, id: u64, pass: Pass, out: &mut Vec<Action>) {
        let now = self.now();
        let link = self.link;
        let Some(run) = self.runs.get_mut(&id) else {
            return;
        };
        let each = run.each;
        let Some(cur) = run.cur.as_mut() else {
            return;
        };
        cur.outcome = Some(pass.clone());
        let Pass::Ran(answer) = &pass else {
            self.finish_cur(id, out);
            return;
        };
        let ask: BTreeSet<(Vec<u8>, String, String)> = answer
            .streamable()
            .map(|need| {
                (
                    need.content_hash.clone(),
                    need.os_ref.clone(),
                    need.version_token.clone(),
                )
            })
            .collect();
        if ask.is_empty() || (answer.confirmed_parts == 0 && cur.recent_asks.contains(&ask)) {
            // A change of the network during a pass starts no pass of its own.
            let link_moved = link.online && link != cur.link && answer.stopped != Stopped::Moved;
            if (link_moved || (answer.restore_more && answer.stopped == Stopped::Empty))
                && (each == 0 || remaining(each, cur.started, now) > MIN_ROUND_MS)
            {
                self.next_round(id, out);
            } else {
                self.finish_cur(id, out);
            }
            return;
        }
        if cur.recent_asks.len() == 8 {
            cur.recent_asks.pop_front();
        }
        cur.recent_asks.push_back(ask);
        let started = cur.started;
        if each > 0 && remaining(each, started, now) <= MIN_ROUND_MS {
            self.finish_cur(id, out);
            return;
        }
        cur.stage = Stage::Streaming;
        self.stream_queue.push_back(id);
        self.pump_stream(out);
    }

    /// A run whose pass stopped for the check waits for it; one inside a window the OS granted ends.
    fn stand_aside(&mut self, id: u64, pass: Pass, out: &mut Vec<Action>) {
        let Some(run) = self.runs.get_mut(&id) else {
            return;
        };
        let timed = run.window.is_some();
        let Some(cur) = run.cur.as_mut() else {
            return;
        };
        cur.outcome = Some(pass);
        if timed {
            self.owed = true;
            self.finish_cur(id, out);
        } else {
            cur.stage = Stage::Aside;
        }
    }

    fn outcome_of(&self, id: u64) -> Pass {
        self.runs
            .get(&id)
            .and_then(|run| run.cur.as_ref())
            .and_then(|cur| cur.outcome.clone())
            .unwrap_or(Pass::Unavailable)
    }

    /// Start the next stream when none is in flight.
    fn pump_stream(&mut self, out: &mut Vec<Action>) {
        while self.streaming.is_none() && !self.checking {
            let Some(id) = self.stream_queue.pop_front() else {
                return;
            };
            let Some(cur) = self.runs.get(&id).and_then(|run| run.cur.as_ref()) else {
                continue;
            };
            let needs = match &cur.outcome {
                Some(Pass::Ran(answer)) => answer.streamable().cloned().collect(),
                _ => Vec::new(),
            };
            self.streaming = Some(id);
            out.push(Action::Stream {
                vault: cur.vault.clone(),
                needs,
            });
        }
    }

    /// The items landed: the pass runs again, without a second snapshot. The
    /// member's ask covers the whole pass, so `asked` rides every round.
    fn next_round(&mut self, id: u64, out: &mut Vec<Action>) {
        let now = self.now();
        let conditions = self.conditions();
        let Some(run) = self.runs.get_mut(&id) else {
            return;
        };
        let reason = run.reason;
        let each = run.each;
        let Some(cur) = run.cur.as_mut() else {
            return;
        };
        let vault = cur.vault.clone();
        if self.busy.contains(&vault) {
            cur.outcome = Some(Pass::Busy);
            self.finish_cur(id, out);
            return;
        }
        cur.stage = Stage::Draining;
        let mut request = conditions.request(remaining(each, cur.started, now), reason);
        request.wants_snapshot = false;
        request.reach_now = std::mem::replace(&mut cur.link, conditions.link) != conditions.link;
        self.busy.insert(vault.clone());
        out.push(Action::Drain { vault, request });
    }

    /// The run is done with this vault: report the latest outcome, take the next.
    fn finish_cur(&mut self, id: u64, out: &mut Vec<Action>) {
        let outcome = self.outcome_of(id);
        self.end_vault(id, outcome, out);
        self.advance(id, out);
    }

    fn end_vault(&mut self, id: u64, pass: Pass, out: &mut Vec<Action>) {
        let Some(run) = self.runs.get_mut(&id) else {
            return;
        };
        let Some(cur) = run.cur.take() else {
            return;
        };
        run.at += 1;
        run.outcomes.push(Outcome {
            vault_id: cur.vault.clone(),
            pass: pass.clone(),
            reason: run.reason,
        });
        // ONE VAULT'S PASS ENDED: its answer is what the status line is read
        // from, and a `MOVED` vault is frozen by the shelf.
        if matches!(&pass, Pass::Ran(answer) if answer.stopped == Stopped::Moved) {
            self.moved.insert(cur.vault.clone());
        }
        if matches!(&pass, Pass::Ran(answer) if answer.restore_waiting) {
            out.push(Action::Timer {
                name: RESTORE_TIMER.to_owned(),
                after: Duration::from_millis(RESTORE_RETRY_MS),
            });
        }
        if let Pass::Ran(answer) = &pass
            && answer.retry_after_ms > 0
        {
            out.push(Action::Timer {
                name: REACH_TIMER.to_owned(),
                after: Duration::from_millis(answer.retry_after_ms),
            });
        }
        self.last.insert(cur.vault.clone(), pass);
        out.push(Action::Changed);
    }

    fn finish(&mut self, id: u64, out: &mut Vec<Action>) {
        let Some(run) = self.runs.remove(&id) else {
            return;
        };
        if run.leaving() {
            if !run.nudged && run.outcomes.iter().any(|outcome| self.left(&outcome.pass)) {
                out.push(Action::Nudge);
            }
            if !self.leaving() {
                out.push(Action::CancelTimer {
                    name: LEAVING_TIMER.to_owned(),
                });
            }
        }
        if let Some(window) = run.window {
            out.push(Action::WindowDone {
                window,
                drained: all_drained(&run.outcomes),
            });
        }
        if run.reason == Reason::BackUpNow {
            out.push(Action::LongRun(false));
        }
        out.push(Action::Changed);
    }

    /// Whether a pass that runs on leaving the app is still going.
    fn leaving(&self) -> bool {
        self.runs.values().any(Run::leaving)
    }

    /// Whether `pass` left something a window soon could move without the member: not what waits
    /// for them, for a network their rule asks for, or for a gateway that said no.
    fn left(&self, pass: &Pass) -> bool {
        let Pass::Ran(answer) = pass else {
            return *pass != Pass::Unpaired;
        };
        match answer.stopped {
            Stopped::Deadline => true,
            Stopped::Refused | Stopped::Untrusted | Stopped::Moved => false,
            // Nobody waits for a gateway: none is paired.
            Stopped::Unreachable if answer.retry_after_ms == 0 => false,
            Stopped::Empty | Stopped::Unreachable => {
                answer.restore_more
                    || answer.streamable().next().is_some()
                    || self.owes(&answer.classes)
            }
        }
    }

    fn owes(&self, classes: &[wire::ClassStatus]) -> bool {
        use wire::{BackupClass, WaitReason};
        let mut request = self.conditions().request(0, Reason::EnteredBackground);
        // The window waits for a network, so having none now holds nothing back.
        request.metered &= self.link.online;
        let rule = drive::Conditions::of(&request);
        classes.iter().any(|row| {
            let class = match row.class() {
                BackupClass::Records => {
                    return !row.backed_up && rule.admits(drive::Class::Records, false);
                }
                BackupClass::Thumbnails => drive::Class::Thumbnails,
                BackupClass::Originals => drive::Class::Originals,
                BackupClass::Unspecified => return false,
            };
            rule.admits(class, false)
                && row.waiting.iter().any(|waiting| {
                    matches!(
                        waiting.reason(),
                        WaitReason::Bytes | WaitReason::Window | WaitReason::Gateway
                    )
                })
        })
    }
}

impl Run {
    fn leaving(&self) -> bool {
        self.reason == Reason::EnteredBackground
    }
}

/// What is left of a vault's share of the budget; `0` is "no deadline".
fn remaining(each: u64, started: u64, now: u64) -> u64 {
    if each == 0 {
        return 0;
    }
    // NEVER 0: that would read as "no deadline" to the core.
    each.saturating_sub(now.saturating_sub(started)).max(1)
}
