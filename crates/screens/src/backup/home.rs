//! `backup.home` — ONE HONEST LINE AND THREE CONTROLS (#1080; seam contract A11),
//! and where the recovery key is (R-ONBOARD-10).
//!
//! The line at the top is [`super::line`]'s, the value Home draws too. The three
//! controls are the member's transfer rule (one setting with one store, the
//! phone's), "Include videos", and "Back up now". Under them, the RECOVERY KEY:
//! where it is, read from the stores each time, a warning when it is on this
//! phone alone and the member has not said they saved a copy, and the controls to
//! show it and to move it into or out of the keychain. The destinations are the
//! gateways this vault backs up to; adding one is the pairing page's (a route in
//! the view), and forgetting one drops this phone's pairing and revokes its token
//! there, so it asks nothing first.
//!
//! ## What re-reads it
//!
//! The reading is the named query `shell.backup-status`. The core announces a
//! change to its `backup` pseudo-table after every door that moves the ledger (a
//! pass anywhere, a pairing, a forget) and the vault's `blob` table moves with the
//! content counts, so a pass this screen did not start moves the line here too. A
//! "Back up now" run that goes on is re-read every [`PROGRESS_EVERY`] so its count
//! moves as the gateway confirms: a pass over a big library runs for minutes, and
//! a count that stood at "0 of 47" while gigabytes reached the gateway would be a
//! screen not saying what it knew.

use std::collections::VecDeque;
use std::time::Duration;

use centraid_api_proto::core_v1 as wire;
use wire::screen_event::Kind as E;

use super::claim::bytes;
use super::doors::{self, Done};
use super::key::KeyCustody;
use super::reading::{self, Destination, Footing, Standing};
use super::rule::{self, TransferRule};
use super::{card, classes, line, routes, states};
use crate::custody::secrets::{self, KeyMove, VaultSecrets};
use crate::kit::read::{Note, Page, Reading};
use crate::pairing::discovery::Rediscovery;
use crate::screen::{Ctx, Screen};
use crate::strings::{Locale, backup as words, backup_home, fill};

/// How often a running "Back up now" is re-read: a status read dials nothing, so
/// it is cheap.
pub const PROGRESS_EVERY: Duration = Duration::from_secs(2);
const PROGRESS_TIMER: &str = PROGRESS_TIMER_NAME;

/// The name of the timer that re-reads a run that goes on.
pub const PROGRESS_TIMER_NAME: &str = "backup.progress";
/// The page says how long ago things happened, so it is drawn again while it stays open.
const CLOCK_EVERY: Duration = Duration::from_secs(60);
pub const CLOCK_TIMER: &str = "backup.clock";

/// The registry factory.
#[must_use]
pub fn build(route: &wire::Route, secrets: &VaultSecrets) -> Option<Box<dyn Screen>> {
    let mut screen = Backup::new(secrets.clone());
    if let Some(wire::route::Args::BackupHome(args)) = &route.args {
        screen.options = args.options;
        screen.from_settings = args.from_settings;
        screen.device = Some(args.gateway_id.clone()).filter(|id| !id.is_empty());
    }
    Some(Box::new(screen))
}

/// One batch of secret ops in flight, and what to do with its answers.
enum Job {
    /// Everything this phone keeps, then the rule and the videos bit.
    Load,
    Rule(TransferRule),
    Videos,
    /// The recovery-key prompt was answered: remember it.
    Prompt,
    /// The notification ask was dismissed with Not now: remember it.
    NotifyDismissed,
    /// The device-store delete of a forgotten gateway's token (#1191 E12).
    Forget(Vec<wire::SecretOp>),
    /// Moving the recovery key into the keychain, or out of it: the first batch,
    /// then (once it said whether the platform took it) the second.
    Seed {
        write: KeyMove,
        on: bool,
        stage: Stage,
    },
}

enum Stage {
    First,
    Second,
}

/// What the last act did, or why it could not: one clause, never a toast.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Notice {
    #[default]
    None,
    /// What was done, finished when it was made.
    Done(String),
    /// What could not be done, or is left to the member.
    Said(String),
    /// The keychain did not take the key where the member asked; the place is
    /// named at the draw, from what the platform says it is.
    KeyNotMoved,
}

struct Backup {
    secrets: VaultSecrets,
    /// The backup device this instance is the page of; `None` is the Backup list.
    device: Option<String>,
    /// This instance is Backup options.
    options: bool,
    /// This instance stands over Settings.
    from_settings: bool,
    /// The latest reading, kept across a refresh that fails.
    standing: Option<Standing>,
    /// The first read did not come back.
    failed: bool,
    /// A re-read failed over what is shown: the page says so in one sentence (#1185).
    refresh_failed: bool,
    /// What this phone keeps: the first answer has come (or the shell could not
    /// give it), so the controls are drawn from it and not from defaults.
    settled: bool,
    rule: TransferRule,
    include_videos: bool,
    /// The one-time recovery-key prompt was answered (read from the device store).
    key_prompt_answered: bool,
    notify_ask_dismissed: bool,
    /// The platform took a background window; `None` before it says.
    registered: Option<bool>,
    /// The platform's reading of its synchronised store; `None` before it says.
    synced: Option<wire::SyncedSecretsStatus>,
    backing_up_now: bool,
    tries_before: u64,
    /// The browse for a gateway that moved to another address (#1080): on while the core says
    /// items wait for a backup device that does not answer, and only while this page is in front.
    rediscovery: Rediscovery,
    /// The app is in front. A browse is foreground work.
    foreground: bool,
    /// A browse found the gateway and the core kept its new address: it is not browsed for again
    /// until this page opens anew (the next pass is what reaches it).
    found: bool,
    notice: Notice,
    /// Rises with every notice, so the same words twice are two lines.
    said: u64,
    /// A device was paired while this page was open: the notification question is due once.
    just_paired: bool,
    /// The device being forgotten.
    forgetting: Option<String>,
    /// The keychain move the member asked for and has not answered yet: `Some(on)` while the
    /// confirm is up (owner, 2026-11-30). Nothing moves until they press Move.
    key_move: Option<bool>,
    /// The "Use this phone instead" confirm is up on a vault another phone took over (#1301).
    use_phone: bool,
    /// Secret batches wait their turn: one in flight at a time, so an answer
    /// finds its job.
    in_flight: Option<(Job, Vec<wire::SecretOp>)>,
    waiting: VecDeque<Job>,
}

impl Backup {
    fn new(secrets: VaultSecrets) -> Self {
        Self {
            secrets,
            device: None,
            options: false,
            from_settings: false,
            standing: None,
            failed: false,
            refresh_failed: false,
            settled: false,
            rule: TransferRule::default(),
            include_videos: true,
            key_prompt_answered: false,
            notify_ask_dismissed: false,
            registered: None,
            synced: None,
            backing_up_now: false,
            tries_before: 0,
            rediscovery: Rediscovery::default(),
            foreground: true,
            found: false,
            key_move: None,
            use_phone: false,
            notice: Notice::None,
            said: 0,
            just_paired: false,
            forgetting: None,
            in_flight: None,
            waiting: VecDeque::new(),
        }
    }

    // ---- reading ----------------------------------------------------------

    fn read(&mut self, ctx: &Ctx) {
        let going = self.secrets.conductor().back_up_now_going();
        if self.backing_up_now && !going {
            self.backing_up_now = false;
            ctx.cancel_timer(PROGRESS_TIMER);
        }
        match reading::load(ctx) {
            Reading::Data(standing) => {
                self.standing = Some(standing);
                self.failed = false;
                self.refresh_failed = false;
            }
            // A REFRESH THAT FAILS KEEPS WHAT WAS READ, under one sentence; a first read that fails
            // is a failure, never an empty reading.
            _ => {
                self.failed = self.standing.is_none();
                self.refresh_failed = self.standing.is_some();
            }
        }
        if going && !self.backing_up_now {
            self.run_began(ctx);
        }
    }

    fn reading(&self) -> Option<&reading::Reading> {
        self.standing.as_ref().map(|standing| &standing.reading)
    }

    fn destinations(&self) -> &[Destination] {
        self.reading()
            .map_or(&[], |reading| reading.destinations.as_slice())
    }

    fn frozen(&self) -> bool {
        self.reading().is_some_and(|reading| reading.frozen)
    }

    fn now_ms(&self) -> i64 {
        self.standing.as_ref().map_or(0, |standing| standing.now_ms)
    }

    /// Back up now needs a gateway that takes a backup now (not paused, not moved to another
    /// phone), a vault that has not moved, and no run already going.
    fn can_back_up_now(&self) -> bool {
        !self.backing_up_now
            && self.a_device_takes_backups()
            && !self.frozen()
            && !self.reading().is_some_and(|reading| reading.damaged)
    }

    fn a_device_takes_backups(&self) -> bool {
        self.destinations()
            .iter()
            .any(|d| !matches!(d.footing(), Footing::Paused | Footing::Moved))
    }

    fn label_of(&self, locale: Locale, gateway_id: &str) -> String {
        self.destinations()
            .iter()
            .find(|destination| destination.gateway_id == gateway_id)
            .map(|destination| destination.label.trim())
            .filter(|label| !label.is_empty())
            .map_or_else(|| words::backup_unnamed(locale), str::to_owned)
    }

    fn key(&self, ctx: &Ctx) -> KeyCustody {
        KeyCustody::read(
            ctx.locale(),
            &self.secrets,
            ctx.platform(),
            self.synced.as_ref(),
        )
    }

    // ---- secret batches ---------------------------------------------------

    /// Send `job`'s batch now, or after the one in flight.
    fn run(&mut self, job: Job) -> Vec<wire::Effect> {
        if self.in_flight.is_some() {
            self.waiting.push_back(job);
            return Vec::new();
        }
        self.send(job)
    }

    fn send(&mut self, job: Job) -> Vec<wire::Effect> {
        let ops = match &job {
            Job::Load => {
                let mut ops = VaultSecrets::load_ops();
                ops.extend(rule::read_ops());
                ops
            }
            Job::Rule(rule) => vec![rule::write_rule(*rule)],
            Job::Videos => vec![rule::write_include_videos(self.include_videos)],
            Job::Prompt => vec![rule::write_key_prompt_answered()],
            Job::NotifyDismissed => vec![rule::write_notify_ask_dismissed()],
            Job::Forget(ops) => ops.clone(),
            Job::Seed { write, stage, .. } => match stage {
                Stage::First => write.first(),
                // The second batch is built from the first's answers, in `answered`.
                Stage::Second => Vec::new(),
            },
        };
        let effect = secrets::effect(ops.clone());
        self.in_flight = Some((job, ops));
        vec![effect]
    }

    /// Two Backup pages can stand at once, behind the band and inside Settings: what the member did
    /// from one is said there.
    fn is_the_page(&self, from_settings: bool) -> bool {
        self.device.is_none() && !self.options && self.from_settings == from_settings
    }

    /// The question is asked once, whatever the answer was.
    fn notify_answered(&mut self) -> Vec<wire::Effect> {
        self.just_paired = false;
        self.notify_ask_dismissed = true;
        self.run(Job::NotifyDismissed)
    }

    /// WHETHER THE GATEWAY WILL REFUSE THIS PHONE NOW is said either way (#1080): a token the gateway
    /// was not told about stays live there until its operator revokes it.
    fn say_forgot(&mut self, locale: Locale, name: &str, revoked: bool) {
        self.just_paired = false;
        let named = [("name", name)];
        self.say(if revoked {
            Notice::Done(fill(&words::backup_forgotten_revoked(locale), &named))
        } else {
            Notice::Said(fill(&words::backup_forgotten_not_revoked(locale), &named))
        });
    }

    fn say(&mut self, notice: Notice) {
        self.said += 1;
        self.notice = notice;
    }

    fn next_job(&mut self) -> Vec<wire::Effect> {
        match self.waiting.pop_front() {
            Some(job) => self.send(job),
            None => Vec::new(),
        }
    }

    fn secrets_answered(&mut self, batched: &wire::SecretBatched, ctx: &Ctx) -> Vec<wire::Effect> {
        let Some((job, ops)) = self.in_flight.take() else {
            return Vec::new();
        };
        let answers = &batched.answers;
        match job {
            Job::Load => {
                self.secrets.absorb(&ops, answers);
                // THE RULE AND THE VIDEOS BIT are the last two answers; a shell
                // that failed the batch gives the defaults, which are the
                // conservative ones.
                let (rule, include) = rule::from_answers(answers.get(2..).unwrap_or_default());
                self.rule = rule;
                self.include_videos = include;
                self.key_prompt_answered =
                    rule::key_prompt_answered(answers.get(2..).unwrap_or_default());
                self.notify_ask_dismissed =
                    rule::notify_ask_dismissed(answers.get(2..).unwrap_or_default());
                self.settled = true;
            }
            Job::Prompt | Job::NotifyDismissed => {}
            Job::Forget(_) => self.secrets.absorb(&ops, answers),
            Job::Rule(_) | Job::Videos => {
                // Written as the member set it; a store that refused leaves the
                // value on screen until the next load says what it holds.
                //
                // THE PASS SERVICE READS THE SAME CACHE, so it is folded in
                // before it is told. A rule that stuck is a new constraint on
                // every window the OS holds: the service asks for them again
                // and starts a pass, in this call, with no help from the shell.
                self.secrets.absorb(&ops, answers);
                if answers.iter().all(|answer| answer.ok) {
                    self.secrets
                        .conductor()
                        .ask(ctx, wire::pass_asked::Ask::RuleChanged);
                }
            }
            Job::Seed {
                write,
                on,
                stage: Stage::First,
            } => {
                self.secrets.absorb(&ops, answers);
                let second = write.second(answers);
                if second.is_empty() {
                    self.key_moved(on, ctx);
                } else {
                    let effect = secrets::effect(second.clone());
                    self.in_flight = Some((
                        Job::Seed {
                            write,
                            on,
                            stage: Stage::Second,
                        },
                        second,
                    ));
                    return vec![effect];
                }
            }
            Job::Seed {
                on,
                stage: Stage::Second,
                ..
            } => {
                self.secrets.absorb(&ops, answers);
                self.key_moved(on, ctx);
            }
        }
        self.next_job()
    }

    /// The key was asked to move: say so only when it did not end up where it was
    /// asked to.
    fn key_moved(&mut self, on: bool, ctx: &Ctx) {
        if self.secrets.key_synced() == on {
            ctx.redraw_all();
            self.notice = Notice::None;
        } else {
            self.say(Notice::KeyNotMoved);
        }
    }

    // ---- events -----------------------------------------------------------

    fn open(&mut self, ctx: &Ctx) -> Vec<wire::Effect> {
        self.notice = Notice::None;
        self.foreground = true;
        self.found = false;
        self.read(ctx);
        ctx.start_timer(CLOCK_TIMER, CLOCK_EVERY);
        let mut effects = self.run(Job::Load);
        effects.extend(self.rediscover());
        effects.push(wire::Effect {
            kind: Some(wire::effect::Kind::SyncedProbe(wire::SyncedSecretsProbe {})),
        });
        effects.push(wire::Effect {
            kind: Some(wire::effect::Kind::BackgroundProbe(
                wire::BackgroundProbe {},
            )),
        });
        effects
    }

    /// A PAIRED GATEWAY THAT DOES NOT ANSWER AT THE ADDRESS THE LEDGER KEPT is looked for on the
    /// local network. The core says so itself: items wait for `WaitReason::Gateway` (the last pass
    /// reached no paired gateway). The browse is on for exactly as long as that is true, this page
    /// is in front and the app is in the foreground; the matching, and the core's check that the
    /// machine at a new address is that gateway, are `pairing::discovery`'s.
    fn rediscover(&mut self) -> Vec<wire::Effect> {
        let lost = self.foreground
            && !self.found
            && !self.frozen()
            && !self.destinations().is_empty()
            && self
                .reading()
                .is_some_and(|reading| reading.waiting_for(wire::WaitReason::Gateway) > 0);
        if lost {
            self.rediscovery.start()
        } else {
            self.rediscovery.stop()
        }
    }

    fn back_up_now(&mut self, ctx: &Ctx) -> Vec<wire::Effect> {
        if !self.can_back_up_now() {
            return Vec::new();
        }
        self.run_began(ctx);
        self.notice = Notice::None;
        // THE PASS CONDUCTOR RUNS IT, as it runs every pass: the camera-roll walk first, the
        // long run the platform keeps alive (iOS's keep-awake and background session, Android's
        // foreground job), and the drain under the member's rule and the link the platform
        // reports, never a link this screen guessed.
        self.secrets
            .conductor()
            .ask(ctx, wire::pass_asked::Ask::BackUpNow);
        Vec::new()
    }

    /// The run is the conductor's, whichever page asked for it: this one draws it for as long as the
    /// conductor holds it.
    fn run_began(&mut self, ctx: &Ctx) {
        self.backing_up_now = true;
        self.tries_before = self.reading().map_or(0, |reading| reading.gateway_tries);
        ctx.start_timer(PROGRESS_TIMER, PROGRESS_EVERY);
    }

    fn forget(&mut self, gateway_id: &str, ctx: &Ctx) -> Vec<wire::Effect> {
        // ONLY A GATEWAY THE SCREEN IS DRAWING can be forgotten from it, and none
        // on a vault that moved.
        if self.frozen()
            || self.forgetting.is_some()
            || !self
                .destinations()
                .iter()
                .any(|destination| destination.gateway_id == gateway_id)
        {
            return Vec::new();
        }
        self.notice = Notice::None;
        self.forgetting = Some(gateway_id.to_owned());
        ctx.vault_async(
            &doors::forget_tag(gateway_id),
            doors::forget_request(gateway_id),
        );
        Vec::new()
    }

    /// Lift the deletes a device is holding. ONLY A DEVICE THE ROW OFFERS IT FOR is asked: the
    /// signed undo is a write, so a paused or moved device cannot take it.
    fn undo(&mut self, gateway_id: &str, ctx: &Ctx) -> Vec<wire::Effect> {
        if self.frozen()
            || !self
                .destinations()
                .iter()
                .any(|d| d.gateway_id == gateway_id && states::can_undo(d))
        {
            return Vec::new();
        }
        self.notice = Notice::None;
        ctx.vault_async(
            &doors::undo_tag(gateway_id),
            doors::undo_request(gateway_id),
        );
        Vec::new()
    }

    fn ask_key_move(&mut self, on: bool, ctx: &Ctx) {
        let key = self.key(ctx);
        // ONLY A MOVE THE SCREEN OFFERS: a key held, a keychain to move it to, and
        // somewhere it is not already.
        self.key_move = (key.held && !key.place.is_empty() && on != key.synced).then_some(on);
    }

    fn set_key_sync(&mut self, on: bool, ctx: &Ctx) -> Vec<wire::Effect> {
        let key = self.key(ctx);
        if !key.held || key.place.is_empty() || on == key.synced {
            return Vec::new();
        }
        let Some(write) = self.secrets.move_key(on) else {
            return Vec::new();
        };
        self.notice = Notice::None;
        self.run(Job::Seed {
            write,
            on,
            stage: Stage::First,
        })
    }

    fn on_event(&mut self, event: wire::BackupHomeEvent, ctx: &Ctx) -> Vec<wire::Effect> {
        use wire::backup_home_event::Kind as B;
        match event.kind {
            Some(B::BackUpNow(_)) => self.back_up_now(ctx),
            Some(B::SetIncludeVideos(set)) => {
                self.include_videos = set.include;
                self.notice = Notice::None;
                self.run(Job::Videos)
            }
            Some(B::RuleChosen(chosen)) => {
                let rule = TransferRule::of(Some(&chosen.stored));
                self.rule = rule;
                self.notice = Notice::None;
                self.run(Job::Rule(rule))
            }
            Some(B::ForgetDestination(forget)) => self.forget(&forget.gateway_id, ctx),
            // UNDO IS THE CORE'S: the row offers it only once the reading says the phone holds
            // deletes there (#1191), and the signed undo is the core's door, not built yet.
            Some(B::UndoHeld(undo)) => self.undo(&undo.gateway_id, ctx),
            Some(B::SetKeySync(set)) => {
                self.ask_key_move(set.on, ctx);
                Vec::new()
            }
            Some(B::KeyMoveConfirmed(_)) => match self.key_move.take() {
                Some(on) => self.set_key_sync(on, ctx),
                None => Vec::new(),
            },
            Some(B::KeyMoveCancelled(_)) => {
                self.key_move = None;
                Vec::new()
            }
            Some(B::UsePhonePressed(_)) => {
                self.use_phone = self.frozen();
                Vec::new()
            }
            Some(B::UsePhoneCancelled(_)) => {
                self.use_phone = false;
                Vec::new()
            }
            // CONTINUE IS THE ORDINARY RESTORE (#1301): the same door Home's restore opens, with
            // its owner check, key, pairing code and verification. No second takeover path.
            Some(B::UsePhoneConfirmed(_)) => {
                if !std::mem::take(&mut self.use_phone) || !self.frozen() {
                    return Vec::new();
                }
                ctx.post(
                    crate::shell::HOME,
                    wire::ScreenEvent {
                        kind: Some(E::Home(wire::HomeEvent {
                            kind: Some(wire::home_event::Kind::Restore(
                                wire::home_event::RestorePressed {},
                            )),
                        })),
                    },
                );
                Vec::new()
            }
            Some(B::KeyPromptAnswered(_)) => {
                self.key_prompt_answered = true;
                self.run(Job::Prompt)
            }
            // ALLOW NOTIFICATIONS goes to the one notification service, which starts the system prompt
            // through the path Reminders uses.
            Some(B::NotifyAllow(_)) => {
                ctx.alerts().ask(ctx);
                self.notify_answered()
            }
            Some(B::NotifyNotNow(_)) => self.notify_answered(),
            Some(B::Paired(paired)) if self.is_the_page(paired.from_settings) => {
                self.just_paired = true;
                // WHAT WAS ANSWERED ON ANOTHER PAGE IS READ FIRST.
                self.notify_ask_dismissed = true;
                let effects = self.open(ctx);
                self.say(Notice::Done(fill(
                    &crate::strings::pairing::paired_with(ctx.locale()),
                    &[("name", &paired.label)],
                )));
                effects
            }
            Some(B::Forgot(forgot)) if self.is_the_page(forgot.from_settings) => {
                self.say_forgot(ctx.locale(), &forgot.label, forgot.revoked);
                self.read(ctx);
                Vec::new()
            }
            Some(B::Paired(_) | B::Forgot(_)) => Vec::new(),
            Some(B::NotifyOpenSettings(_)) => vec![wire::Effect {
                kind: Some(wire::effect::Kind::CameraRoll(wire::CameraRoll {
                    action: wire::camera_roll::Action::OpenSettings as i32,
                })),
            }],
            Some(B::Retry(_)) => self.open(ctx),
            // RESTORE IS HOME'S: the same door the vault sheet opens, asked from here.
            Some(B::RestorePressed(_)) => {
                ctx.post(
                    crate::shell::HOME,
                    wire::ScreenEvent {
                        kind: Some(E::Home(wire::HomeEvent {
                            kind: Some(wire::home_event::Kind::Restore(
                                wire::home_event::RestorePressed {},
                            )),
                        })),
                    },
                );
                Vec::new()
            }
            None => Vec::new(),
        }
    }

    /// An off-thread job came back.
    fn job_done(&mut self, done: &wire::OffThreadDone, ctx: &Ctx) -> Vec<wire::Effect> {
        let Some(done) = doors::done(&done.tag, &done.bytes) else {
            return Vec::new();
        };
        match done {
            Done::Forgot {
                gateway_id,
                forgotten,
                revoked,
                forget_token,
            } => {
                let locale = ctx.locale();
                let name = self.label_of(locale, &gateway_id);
                let named = [("name", name.as_str())];
                self.forgetting = None;
                if !forgotten {
                    self.say(Notice::Said(fill(
                        &words::backup_forget_failed(locale),
                        &named,
                    )));
                } else if self.device.is_none() {
                    self.say_forgot(locale, &name, revoked);
                } else {
                    // THE LIST UNDER THIS PAGE SAYS IT: this one closes.
                    ctx.post(
                        super::HOME,
                        wire::ScreenEvent {
                            kind: Some(E::BackupHome(wire::BackupHomeEvent {
                                kind: Some(wire::backup_home_event::Kind::Forgot(
                                    wire::backup_home_event::Forgot {
                                        label: name,
                                        revoked,
                                        from_settings: self.from_settings,
                                    },
                                )),
                            })),
                        },
                    );
                }
                // THE TOKEN THE SHELL KEPT GOES WITH THE GATEWAY (E12).
                if let Some((vault_id, gateway_id)) = forget_token {
                    return self.run(Job::Forget(
                        self.secrets.token_delete(&vault_id, &gateway_id),
                    ));
                }
            }
            // NOTHING RESTORED IS NOT A SUCCESS: the holds had already gone or the door did not
            // answer, and the member is told so.
            Done::Undid {
                gateway_id,
                restored,
            } => {
                let locale = ctx.locale();
                let name = self.label_of(locale, &gateway_id);
                let sentence = if restored.is_some_and(|n| n > 0) {
                    words::backup_undone(locale)
                } else {
                    words::backup_undo_failed(locale)
                };
                self.say(Notice::Said(fill(&sentence, &[("name", &name)])));
            }
        }
        self.read(ctx);
        Vec::new()
    }

    fn on_result(&mut self, result: wire::EffectResult, ctx: &Ctx) -> Vec<wire::Effect> {
        use wire::effect_result::Outcome as O;
        // A SHELL THAT FAILS ITS EFFECTS NEVER ANSWERS THE SYNC PROBE, and the recovery-key prompt
        // waits on that answer. A failure with the probe unanswered is the answer "does not
        // synchronise": the key is not carried, so the prompt may be asked. (A failure cannot be told
        // from the probe's own; a later real status replaces this one.)
        if matches!(result.outcome, Some(O::Failed(_))) && self.synced.is_none() {
            self.synced = Some(wire::SyncedSecretsStatus::default());
        }
        match result.outcome {
            Some(O::Secrets(batched)) => self.secrets_answered(&batched, ctx),
            Some(O::SyncedStatus(status)) => {
                self.synced = Some(status);
                Vec::new()
            }
            Some(O::BackgroundStatus(status)) => {
                self.registered = Some(status.registered);
                Vec::new()
            }
            // A WINDOW OF THE BROWSE: what the local network advertised. Each sighting that is a
            // recorded gateway (by its id, not its address) is offered to the core, which dials
            // it with the pinned certificate and keeps only an address that answers as that gateway.
            Some(O::GatewaysSighted(sighted)) => {
                self.rediscovery.sighted(ctx, &sighted);
                Vec::new()
            }
            // A SHELL THAT COULD NOT GIVE THE PHONE'S SETTINGS gives the defaults, which
            // are the conservative ones: the page must not wait for ever on a store
            // that will not answer. (The batch answers short, and `absorb` takes that
            // as a failed batch and changes nothing.)
            Some(O::Failed(_)) if matches!(self.in_flight, Some((Job::Load, _))) => {
                self.secrets_answered(&wire::SecretBatched::default(), ctx)
            }
            // A probe the shell could not perform is an answer of "unknown": the
            // key line says it cannot tell, and no background notice is drawn.
            _ => Vec::new(),
        }
    }

    // ---- drawing ----------------------------------------------------------

    fn rule_choices(&self, locale: Locale) -> Vec<wire::BackupRuleChoice> {
        TransferRule::ALL
            .iter()
            .map(|rule| wire::BackupRuleChoice {
                stored: rule.stored().to_owned(),
                label: rule.label(locale),
                sentence: rule.sentence(locale),
                picked: *rule == self.rule,
            })
            .collect()
    }

    fn destination_row(
        &self,
        locale: Locale,
        zone: &str,
        destination: &Destination,
    ) -> wire::BackupDestinationRow {
        let label = if destination.label.trim().is_empty() {
            words::backup_unnamed(locale)
        } else {
            destination.label.clone()
        };
        let seen = destination.last_seen_ms.map_or_else(
            || words::backup_seen_never(locale),
            |at| {
                fill(
                    &words::backup_seen(locale),
                    &[("when", &line::ago(locale, at, self.now_ms()))],
                )
            },
        );
        // A GATEWAY THAT REFUSED THIS PHONE'S TOKEN says so where it says when it
        // was reached: the way back is to pair it again (#1080, F2).
        let detail = [destination.addrs.first().cloned(), Some(seen)]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
        // WHAT IT HOLDS, THEN HOW IT STANDS ("Holds 5.1 GB · Up to date", BA-3): a row that said
        // nothing would read as health by absence, so every device says its state (#1188, NB1).
        let held = [
            (destination.held_bytes != 0).then(|| {
                fill(
                    &words::backup_held(locale),
                    &[("size", &bytes(destination.held_bytes))],
                )
            }),
            states::refused_photos(locale, destination),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" \u{b7} ");
        // THE NOTES under it, a field of their own: an old backup that cannot be read, a piece
        // sent again, deletes held for a week (#1191, B16).
        let undo_label = if states::can_undo(destination) {
            backup_home::row_undo_action(locale)
        } else {
            String::new()
        };
        // ONE LINE SAYS HOW IT STANDS (BA-3): the card says when the backup was last made, so the
        // row adds a second line only for a device that never acknowledged one.
        let backed_up = if destination.newest_damaged {
            backup_home::row_damaged(locale)
        } else if destination.last_ack_ms.is_none() {
            words::backup_dest_acked_never(locale)
        } else {
            String::new()
        };
        let notes = states::notes(locale, zone, destination, self.now_ms());
        let accessibility_label = [label.as_str(), &held, &backed_up, &detail]
            .into_iter()
            .chain(notes.iter().map(String::as_str))
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(". ");
        wire::BackupDestinationRow {
            gateway_id: destination.gateway_id.clone(),
            accessibility_label,
            label,
            detail,
            held,
            backed_up,
            notes,
            undo_label,
            attention: destination.pair_again
                || destination
                    .last_seen_ms
                    .is_none_or(|at| self.now_ms() - at > line::STALE_MS),
            open: Some(routes::device(&destination.gateway_id, self.from_settings)),
            standing_warns: states::standing_warns(destination),
            standing: String::new(),
        }
    }

    /// How a device stands, for its own page.
    fn standing_of(&self, locale: Locale, destination: &Destination) -> String {
        if destination.footing() == Footing::Current
            && destination.last_ack_ms.is_some()
            && !destination.newest_damaged
            && self
                .reading()
                .is_some_and(|reading| reading.discovery_pending > 0)
        {
            words::backup_discovery_status(locale)
        } else {
            states::standing_words(locale, destination)
        }
    }

    /// A device's own page: its row, and Forget behind a confirm.
    fn device_page(
        &self,
        locale: Locale,
        zone: &str,
        gateway_id: &str,
    ) -> Option<wire::BackupDevicePage> {
        let destination = self
            .destinations()
            .iter()
            .find(|destination| destination.gateway_id == gateway_id)?;
        let mut row = self.destination_row(locale, zone, destination);
        row.standing = self.standing_of(locale, destination);
        if let Some(at) = destination.last_ack_ms {
            row.backed_up = fill(
                &words::backup_dest_acked(locale),
                &[("when", &line::ago(locale, at, self.now_ms()))],
            );
        }
        let name = [("name", row.label.as_str())];
        Some(wire::BackupDevicePage {
            forgetting: self.forgetting.is_some(),
            forget_label: if self.frozen() {
                String::new()
            } else if self.forgetting.is_some() {
                backup_home::forgetting(locale)
            } else {
                words::backup_forget(locale)
            },
            forget_confirm: Some(wire::Confirm {
                title: fill(&backup_home::forget_confirm_title(locale), &name),
                body: fill(&backup_home::forget_confirm_body(locale), &name),
                confirm_label: words::backup_forget(locale),
                destructive: true,
                warning: String::new(),
            }),
            row: Some(row),
        })
    }

    /// The status card, its button withheld while a pass cannot be asked.
    fn status_card(&self, ctx: &Ctx) -> wire::BackupCard {
        let locale = ctx.locale();
        let Some(reading) = self.reading() else {
            return wire::BackupCard::default();
        };
        let mut built = card::status(
            locale,
            ctx.zone(),
            reading,
            self.frozen(),
            if !self.backing_up_now {
                card::Run::None
            } else if reading.gateway_tries == self.tries_before {
                card::Run::Connecting
            } else {
                card::Run::Going
            },
            self.now_ms(),
        );
        if built.action() == wire::BackupCardAction::BackUpNow && !self.can_back_up_now() {
            built.action = wire::BackupCardAction::None as i32;
        }
        built.action_label = card::action_label(locale, reading, built.action());
        built
    }

    fn data(&self, ctx: &Ctx) -> wire::BackupHomeData {
        let locale = ctx.locale();
        let frozen = self.frozen();
        let now = self.now_ms();
        let destinations = self.destinations();
        let stood = line::backlog_stood(self.reading(), frozen, now);
        let key = self.key(ctx);
        let notify_ask = self.notify_ask(ctx);
        let unpaired = !frozen && destinations.is_empty();
        let record_damaged = self.reading().is_some_and(|reading| reading.record_damaged);
        // THE KEY SECTION: nothing at all on a phone holding no key, and a warning until the member
        // says they saved a copy.
        let (key_heading, key_line, key_warning, key_show_label, key_sync_label) =
            if self.settled && key.held && !unpaired {
                (
                    words::backup_key_heading(locale),
                    key.sentence.clone(),
                    !key.saved,
                    if key.words_here {
                        words::backup_key_show(locale)
                    } else {
                        String::new()
                    },
                    if key.place.is_empty() {
                        String::new()
                    } else if key.synced {
                        fill(
                            &words::backup_key_sync_off(locale),
                            &[("place", &key.place)],
                        )
                    } else {
                        fill(&words::backup_key_sync_on(locale), &[("place", &key.place)])
                    },
                )
            } else {
                Default::default()
            };
        let (sentence, kind) = match &self.notice {
            Notice::None => (String::new(), wire::StatusKind::Unspecified),
            Notice::Done(sentence) => (sentence.clone(), wire::StatusKind::Done),
            Notice::Said(sentence) => (sentence.clone(), wire::StatusKind::Unspecified),
            Notice::KeyNotMoved => (
                fill(
                    &words::backup_key_sync_failed(locale),
                    &[("place", &key.place)],
                ),
                wire::StatusKind::Unspecified,
            ),
        };
        let status = wire::StatusLine {
            // ONE THING AT A TIME: the message waits for the question over the page.
            sentence: if notify_ask.is_some() {
                String::new()
            } else {
                sentence
            },
            kind: kind as i32,
            seq: self.said,
            ..Default::default()
        };
        let class_rows = if frozen {
            Vec::new()
        } else {
            self.reading()
                .map(|reading| classes::rows(locale, reading, now))
                .unwrap_or_default()
        };
        let key_summary = if key_heading.is_empty() {
            String::new()
        } else if !key.words_here {
            words::backup_key_summary_missing(locale)
        } else if key.saved {
            words::backup_key_summary_saved(locale)
        } else if key.synced && !key.place.is_empty() {
            fill(
                &words::backup_key_summary_synced(locale),
                &[("place", &key.place)],
            )
        } else {
            words::backup_key_summary_phone(locale)
        };
        let card = self.status_card(ctx);
        let has_options = !frozen && !destinations.is_empty();
        wire::BackupHomeData {
            title: if self.options {
                backup_home::options_title(locale)
            } else {
                words::backup_title(locale)
            },
            apps_heading: if class_rows.is_empty() {
                String::new()
            } else {
                words::backup_classes_heading(locale)
            },
            apps: class_rows,
            card: Some(card),
            setup: (unpaired && !record_damaged).then(|| wire::BackupSetupRow {
                title: backup_home::setup_row(locale),
                detail: backup_home::setup_row_detail(locale),
                open: Some(routes::setup_guide(self.from_settings)),
            }),
            options_label: if has_options {
                backup_home::options_title(locale)
            } else {
                String::new()
            },
            options_detail: if has_options {
                backup_home::options_detail(locale)
            } else {
                String::new()
            },
            options: has_options.then(routes::options),
            options_page: self.options,
            back_label: if self.device.is_some() || self.options {
                words::backup_title(locale)
            } else if self.from_settings {
                crate::strings::settings::settings_title(locale)
            } else {
                String::new()
            },
            rules_footnote: backup_home::options_footnote(locale),
            include_videos_detail: words::backup_include_videos(locale),
            storage_heading: backup_home::options_storage_heading(locale),
            add_destination: (!frozen).then(|| routes::add_destination(self.from_settings)),
            devices_heading: if destinations.is_empty() {
                String::new()
            } else {
                words::backup_devices_heading(locale)
            },
            destinations: destinations
                .iter()
                .map(|destination| self.destination_row(locale, ctx.zone(), destination))
                .collect(),
            key_move: self
                .key_move
                .filter(|_| key.held && !key.place.is_empty())
                .map(|on| {
                    let place = [("place", key.place.as_str())];
                    let short = [("place", key.place_short.as_str())];
                    let (title, body, unsaved, agree) = if on {
                        (
                            backup_home::key_move_on_title(locale),
                            backup_home::key_move_on_body(locale),
                            backup_home::key_move_on_unsaved(locale),
                            backup_home::key_move_on_label(locale),
                        )
                    } else {
                        (
                            backup_home::key_move_off_title(locale),
                            backup_home::key_move_off_body(locale),
                            backup_home::key_move_off_unsaved(locale),
                            backup_home::key_move_off_label(locale),
                        )
                    };
                    let body = fill(&body, &place);
                    wire::Confirm {
                        title: fill(&title, &place),
                        body: if key.saved {
                            body
                        } else {
                            format!("{body} {unsaved}")
                        },
                        confirm_label: fill(&agree, &short),
                        destructive: false,
                        warning: String::new(),
                    }
                }),
            use_phone: self.use_phone.then(|| {
                let device = self.destinations().first().map_or_else(
                    || backup_home::use_phone_device(locale),
                    |destination| destination.label.clone(),
                );
                wire::Confirm {
                    title: backup_home::use_phone_title(locale),
                    body: fill(
                        &backup_home::use_phone_body(locale),
                        &[("device", device.as_str())],
                    ),
                    confirm_label: backup_home::use_phone_continue(locale),
                    destructive: false,
                    warning: String::new(),
                }
            }),
            // NOR FORGOTTEN FROM HERE: the core refuses it, because the gateway's
            // row is where the moved mark lives (#1080, the sweep).
            forget_label: String::new(),
            rule_choices: if frozen {
                Vec::new()
            } else {
                self.rule_choices(locale)
            },
            include_videos: self.include_videos,
            include_videos_label: if frozen {
                String::new()
            } else {
                backup_home::options_videos(locale)
            },
            battery_sentence: if stood {
                words::backup_battery(locale)
            } else {
                String::new()
            },
            battery_label: if stood {
                words::backup_battery_action(locale)
            } else {
                String::new()
            },
            status: Some(status),
            // THE PHONE WILL NOT WAKE CENTRAID, in the platform's own terms.
            background_notice: if self.registered == Some(false) && !frozen {
                if ctx.platform() == "android" {
                    backup_home::background_off_android(locale)
                } else {
                    backup_home::background_off_ios(locale)
                }
            } else {
                String::new()
            },
            key_heading,
            key_line,
            key_warning,
            key_show: (!key_show_label.is_empty()).then(routes::show_key),
            key_show_label,
            key_synced: key.synced,
            key_sync_label,
            travel_heading: words::backup_travel_heading(locale),
            recovery_heading: words::backup_recovery_heading(locale),
            device: self
                .device
                .as_deref()
                .and_then(|id| self.device_page(locale, ctx.zone(), id)),
            close: self
                .device
                .as_deref()
                .is_some_and(|id| !self.destinations().iter().any(|d| d.gateway_id == id)),
            key_summary,
            restore_label: if frozen || unpaired {
                String::new()
            } else {
                crate::strings::home::restore_first_action(locale)
            },
            // THE CHECK needs a device to open a backup on, and a vault still on this phone.
            check_label: if frozen || self.destinations().is_empty() {
                String::new()
            } else {
                crate::strings::backup_check::check_row(locale)
            },
            check_status: if frozen || self.destinations().is_empty() {
                String::new()
            } else {
                self.check_status(locale, now)
            },
            check_warning: self.reading().is_some_and(reading::Reading::newest_damaged),
            posture: if frozen {
                String::new()
            } else {
                Self::posture(locale, ctx.platform())
            },
            check: Some(super::routes::check()),
            // ONCE, AFTER THE FIRST CONFIRMED BACKUP, until the member has saved a copy, and never
            // together with the notification ask: one sheet at a time.
            key_prompt: (!frozen
                && !self.key_prompt_answered
                && !key.saved
                && key.words_here
                && !self.options
                && self.device.is_none()
                && self.reading().is_some_and(|r| r.last_ack_ms.is_some())
                && notify_ask.is_none())
            .then(|| wire::BackupKeyPrompt {
                title: backup_home::key_prompt_title(locale),
                body: backup_home::key_prompt_body(locale),
                save_label: backup_home::key_prompt_save(locale),
                not_now_label: backup_home::key_prompt_not_now(locale),
                save: Some(super::routes::show_key()),
            }),
            notify_ask,
            notify_off: self.notify_off(ctx),
            notify_settings_label: if self.notify_refused(ctx) {
                backup_home::notify_open_settings(locale)
            } else {
                String::new()
            },
        }
    }

    /// "Checked 2 days ago", "Found a problem 2 days ago" or "Opens a copy to prove it restores".
    fn check_status(&self, locale: Locale, now_ms: i64) -> String {
        self.destinations()
            .first()
            .and_then(|device| super::check::last_checked(locale, device, now_ms))
            .unwrap_or_else(|| crate::strings::backup_check::check_row_never(locale))
    }

    /// HOW BACKUP RUNS on this platform, never as continuous: what the OS keeps going after the
    /// member leaves, and that a force-quit stops it until the next launch.
    fn posture(locale: Locale, platform: &str) -> String {
        if platform == "android" {
            [
                backup_home::pass_android_unmetered(locale),
                backup_home::pass_force_quit_android(locale),
            ]
        } else {
            [
                backup_home::pass_posture(locale),
                backup_home::pass_force_quit(locale),
            ]
        }
        .join(" ")
    }

    /// Whether the system said no to notifications: the one case the platform's Settings mends.
    fn notify_refused(&self, ctx: &Ctx) -> bool {
        !self.frozen()
            && !self.destinations().is_empty()
            && ctx.alerts().get().permission == Some(wire::NotificationPermission::Denied)
    }

    /// THE ASK, right after a device was paired and only if it was never answered: the explanation
    /// first, the system prompt only after "Allow notifications".
    fn notify_ask(&self, ctx: &Ctx) -> Option<wire::BackupNotifyAsk> {
        let locale = ctx.locale();
        let asked = ctx.alerts().get().permission == Some(wire::NotificationPermission::NotAsked);
        let first = self.destinations().first()?;
        (self.just_paired && !self.frozen() && asked && !self.notify_ask_dismissed).then(|| {
            wire::BackupNotifyAsk {
                title: fill(
                    &backup_home::notify_ask_title(locale),
                    &[("name", &line::device_name(locale, first))],
                ),
                body: backup_home::notify_ask_body(locale),
                allow_label: backup_home::notify_ask_allow(locale),
                not_now_label: backup_home::notify_ask_not_now(locale),
            }
        })
    }

    /// What the phone says when backup alerts cannot arrive on time; empty while they can, and
    /// while the ask above is the thing on screen.
    fn notify_off(&self, ctx: &Ctx) -> String {
        let facts = ctx.alerts().get();
        if self.frozen()
            || self.destinations().is_empty()
            || facts.permission == Some(wire::NotificationPermission::NotAsked)
        {
            return String::new();
        }
        facts
            .line_for(ctx.locale(), crate::kit::permission::Channel::Backup)
            .unwrap_or_default()
    }
}

impl Screen for Backup {
    fn update(&mut self, event: wire::ScreenEvent, ctx: &Ctx) -> Vec<wire::Effect> {
        match event.kind {
            Some(E::Appeared(_)) => self.open(ctx),
            Some(E::BackupHome(event)) => self.on_event(event, ctx),
            // The ledger or the vault's files moved, or a run that goes on is due
            // another look: read again.
            Some(E::DataChanged(_)) => {
                self.read(ctx);
                self.rediscover()
            }
            Some(E::TimerFired(fired)) if fired.timer == PROGRESS_TIMER => {
                if self.backing_up_now {
                    self.read(ctx);
                    ctx.start_timer(PROGRESS_TIMER, PROGRESS_EVERY);
                }
                Vec::new()
            }
            Some(E::TimerFired(fired)) if fired.timer == CLOCK_TIMER => {
                if self.foreground {
                    if let (Some(standing), Some(now)) = (&mut self.standing, ctx.now_ms()) {
                        standing.now_ms = now;
                    }
                    ctx.start_timer(CLOCK_TIMER, CLOCK_EVERY);
                }
                Vec::new()
            }
            // BACK IN THE FOREGROUND: the keychain or the background setting may
            // have been turned off meanwhile, and the key is read from the stores
            // each time.
            Some(E::Lifecycle(lifecycle)) if lifecycle.foreground => self.open(ctx),
            // A BROWSE IS FOREGROUND WORK: it ends with the app's front, and with this page.
            Some(E::Lifecycle(_)) => {
                self.foreground = false;
                self.rediscovery.stop()
            }
            Some(E::TabHidden(_)) => {
                if matches!(self.notice, Notice::Done(_)) {
                    self.notice = Notice::None;
                }
                Vec::new()
            }
            Some(E::Left(_)) => self.rediscovery.stop(),
            Some(E::EffectResult(result)) => self.on_result(result, ctx),
            Some(E::OffThreadDone(done)) => {
                // THE CORE'S ANSWER TO AN OFFERED ADDRESS: a kept one ends the browse (the next
                // pass dials it); a refused one leaves the browse on for the next window.
                if self.rediscovery.heard(&done) {
                    if self.rediscovery.refreshed() > 0 && self.rediscovery.pending() == 0 {
                        self.found = true;
                        self.read(ctx);
                        return self.rediscover();
                    }
                    return Vec::new();
                }
                self.job_done(&done, ctx)
            }
            _ => Vec::new(),
        }
    }

    fn view(&self, ctx: &Ctx) -> wire::ViewState {
        let locale = ctx.locale();
        let ready = !self.failed && self.standing.is_some() && self.settled;
        let body = ready.then(|| wire::backup_home_state::Body::Data(Box::new(self.data(ctx))));
        // THE READ (#1185): the core's ledger has no gate, so it is loading, failed, or ready (with
        // the one sentence when a refresh failed over what is shown).
        let page = if self.failed {
            Page::<()>::Failed
        } else if ready {
            Page::Ready {
                data: (),
                note: self.refresh_failed.then(|| Note::refresh_failed(locale)),
            }
        } else {
            Page::loading()
        }
        .wire(
            locale,
            |_| wire::Denied::default(),
            wire::EmptyState::default,
        );
        wire::ViewState {
            kind: Some(wire::view_state::Kind::BackupHome(wire::BackupHomeState {
                body,
                page: Some(page),
            })),
            ..Default::default()
        }
    }
}
