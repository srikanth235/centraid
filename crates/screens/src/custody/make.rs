//! MAKE A VAULT (`words.make`; #1047 E1, R-1047-E1/E2).
//!
//! The order is [`super::enrollment`]'s: what this phone already holds is read
//! first; a phone with no seed MINTS the words (the core's CSPRNG) and has the
//! core turn them into the seed that is stored and settled; the vault is
//! founded after that, keyed from its first commit. On a phone whose key already has a vault (an
//! iPhone keeps its keys when the app is deleted) the new one gets a key of its own, because one key
//! brings one vault back.
//!
//! **THE KEY IS ASKED FOR AFTER THE FIRST BACKUP, ON BOTH PLATFORMS (owner, 2026-11-18).** The
//! seed is kept without a word at creation: in the synchronised store (iCloud Keychain, Google's
//! Block Store) when it will take it, else on this phone alone, and the first backup raises
//! `RecoveryKeyPrompt` (`backup::home`) when no synchronised copy exists. The state this screen
//! draws has no place for a word; showing them is `words.show`'s. A phone holding a seed that
//! arrived from elsewhere is sent to restore first.

use centraid_api_proto::core_v1 as wire;
use wire::screen_event::Kind as E;
use wire::words_make_state::Phase;

use super::enrollment::{Assessed, Env, Job, Out, Progress, Refusal, Runner, Standing};
use super::keeper::{Absent, Found, FoundRefusal, Keeper, KeeperSlot};
use super::secrets::{VaultSecrets, WORDS};
use crate::screen::{Ctx, Screen};
use crate::strings::{Locale, custody as words};

/// What "Try again" does from FAILED.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Retry {
    None,
    Mint,
    Keep,
    Make,
}

#[must_use]
pub fn build(
    secrets: &VaultSecrets,
    keeper: &KeeperSlot,
    _route: &wire::Route,
) -> Option<Box<dyn Screen>> {
    Some(Box::new(Make::new(secrets.clone(), keeper.clone())))
}

/// `words.make`'s machine. **Redacted**: it holds the member's words from the
/// mint until the seed is kept.
pub struct Make {
    secrets: VaultSecrets,
    keeper: KeeperSlot,
    runner: Runner,
    phase: Phase,
    started: bool,
    finished: bool,
    phrase: Vec<String>,
    /// The new vault gets a key of its own, and the entry that key was kept under.
    own: bool,
    entry: Option<String>,
    notice: String,
    retry: Retry,
}

impl std::fmt::Debug for Make {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Make(phase={:?}, <redacted>)", self.phase)
    }
}

fn effect(kind: wire::effect::Kind) -> wire::Effect {
    wire::Effect { kind: Some(kind) }
}

impl Make {
    fn new(secrets: VaultSecrets, keeper: KeeperSlot) -> Self {
        Self {
            secrets,
            keeper,
            runner: Runner::default(),
            phase: Phase::Checking,
            started: false,
            finished: false,
            phrase: Vec::new(),
            own: false,
            entry: None,
            notice: String::new(),
            retry: Retry::None,
        }
    }

    /// Whether the words are held right now. For the tests; never the words.
    #[must_use]
    pub fn holds_words(&self) -> bool {
        !self.phrase.is_empty()
    }

    fn begin(&mut self, job: Job, ctx: &Ctx) -> Vec<wire::Effect> {
        let keeper = self.keeper.get();
        let absent = Absent;
        let keeper: &dyn Keeper = keeper.as_deref().unwrap_or(&absent);
        let env = Env {
            ctx,
            secrets: &self.secrets,
            keeper,
        };
        let progress = self.runner.begin(job, &env);
        self.progressed(progress, ctx)
    }

    fn answered(&mut self, result: &wire::EffectResult, ctx: &Ctx) -> Vec<wire::Effect> {
        let keeper = self.keeper.get();
        let absent = Absent;
        let keeper: &dyn Keeper = keeper.as_deref().unwrap_or(&absent);
        let env = Env {
            ctx,
            secrets: &self.secrets,
            keeper,
        };
        match self.runner.answered(result, &env) {
            Some(progress) => self.progressed(progress, ctx),
            None => Vec::new(),
        }
    }

    fn progressed(&mut self, progress: Progress, ctx: &Ctx) -> Vec<wire::Effect> {
        let mut effects = progress.effects;
        if let Some(out) = progress.out {
            // A CLOSED FLOW HEARS NO ANSWER: one that arrives after the member
            // left changes nothing they can see.
            if !self.finished {
                effects.extend(self.job_done(out, ctx));
            }
        }
        effects
    }

    fn job_done(&mut self, out: Out, ctx: &Ctx) -> Vec<wire::Effect> {
        match out {
            Out::Assessed(assessed) => self.standing(assessed, ctx),
            Out::Kept(refusal) => self.kept(refusal, ctx),
            Out::OwnKept(Err(why)) => self.kept(Some(why), ctx),
            Out::OwnKept(Ok(entry)) => {
                self.entry = Some(entry);
                self.kept(None, ctx)
            }
            Out::Made(found) => self.made(found, ctx.locale()),
            Out::Restored(_) | Out::Rekeyed(_) | Out::Done => Vec::new(),
        }
    }

    fn standing(&mut self, assessed: Assessed, ctx: &Ctx) -> Vec<wire::Effect> {
        if self.phase != Phase::Checking {
            return Vec::new();
        }
        match assessed.standing {
            Standing::Unavailable => {
                self.fail(words::read_key_failed(ctx.locale()), Retry::Mint);
                Vec::new()
            }
            // NO WORDS YET: mint them now.
            Standing::NoSeed => self.mint(ctx),
            Standing::Spent => {
                self.own = true;
                self.mint(ctx)
            }
            Standing::Settled => {
                self.phase = Phase::Making;
                self.make(ctx)
            }
            Standing::Unsettled => {
                self.phase = Phase::RestoreFirst;
                Vec::new()
            }
        }
    }

    fn mint(&mut self, ctx: &Ctx) -> Vec<wire::Effect> {
        if self.phase != Phase::Checking {
            return Vec::new();
        }
        let minted = super::door::mint(ctx).filter(|minted| minted.len() == WORDS);
        let Some(minted) = minted else {
            self.fail(words::mint_failed(ctx.locale()), Retry::Mint);
            return Vec::new();
        };
        // KEPT WITHOUT BEING SHOWN, ON BOTH PLATFORMS (owner, 2026-11-18): the key is asked for after
        // the first backup (`RecoveryKeyPrompt`), where it is worth something. The synchronised
        // store takes it when it can, else this phone alone does, and the Backup tab says which.
        self.phase = Phase::Making;
        self.phrase = minted;
        self.keep(ctx)
    }

    fn kept(&mut self, refusal: Option<Refusal>, ctx: &Ctx) -> Vec<wire::Effect> {
        if self.phase != Phase::Making {
            return Vec::new();
        }
        let locale = ctx.locale();
        match refusal {
            None => {
                self.phrase.clear();
                self.make(ctx)
            }
            Some(Refusal::DifferentWords) => {
                self.phrase.clear();
                self.fail(words::different_words(locale), Retry::None);
                Vec::new()
            }
            Some(Refusal::StoreUnavailable) => {
                self.phrase.clear();
                self.fail(words::read_key_failed(locale), Retry::Mint);
                Vec::new()
            }
            Some(Refusal::NotAPhrase) => {
                self.phrase.clear();
                self.fail(words::mint_failed(locale), Retry::Mint);
                Vec::new()
            }
            // The words are still held, so "Try again" keeps the same ones.
            Some(Refusal::StoreRefused) => {
                self.fail(words::keep_failed(locale), Retry::Keep);
                Vec::new()
            }
        }
    }

    fn make(&mut self, ctx: &Ctx) -> Vec<wire::Effect> {
        self.begin(Job::make(self.entry.clone(), None), ctx)
    }

    fn made(&mut self, found: Found, locale: Locale) -> Vec<wire::Effect> {
        if self.phase != Phase::Making {
            return Vec::new();
        }
        match found {
            Found::Made(_) => {
                self.phrase.clear();
                self.finished = true;
            }
            Found::Refused(why) => {
                let sentence = match why {
                    FoundRefusal::NoCore => words::found_no_core(locale),
                    FoundRefusal::NotFounded => words::found_not_founded(locale),
                    FoundRefusal::AlreadyHeld => words::found_already_held(locale),
                };
                self.fail(sentence, Retry::Make);
            }
            Found::NoSession => self.fail(words::still_opening(locale), Retry::Make),
        }
        Vec::new()
    }

    fn fail(&mut self, notice: String, retry: Retry) {
        self.phase = Phase::Failed;
        self.notice = notice;
        self.retry = retry;
    }

    fn keep(&mut self, ctx: &Ctx) -> Vec<wire::Effect> {
        let phrase = self.phrase.clone();
        let job = if self.own {
            Job::keep_own(phrase, "")
        } else {
            Job::keep(phrase, true)
        };
        self.begin(job, ctx)
    }

    fn primary(&mut self, ctx: &Ctx) -> Vec<wire::Effect> {
        match self.phase {
            Phase::Failed => match self.retry {
                Retry::Mint => {
                    self.reset();
                    self.begin(Job::assess(), ctx)
                }
                Retry::Keep => {
                    self.phase = Phase::Making;
                    self.notice.clear();
                    self.keep(ctx)
                }
                Retry::Make => {
                    self.phase = Phase::Making;
                    self.notice.clear();
                    self.make(ctx)
                }
                Retry::None => self.leave(),
            },
            _ => Vec::new(),
        }
    }

    fn secondary(&mut self) -> Vec<wire::Effect> {
        match self.phase {
            Phase::Failed | Phase::RestoreFirst => self.leave(),
            _ => Vec::new(),
        }
    }

    /// Open again from the top: what "Try again" after a refused mint does.
    fn reset(&mut self) {
        self.phase = Phase::Checking;
        self.phrase.clear();
        self.own = false;
        self.entry = None;
        self.notice.clear();
        self.retry = Retry::None;
    }

    fn leave(&mut self) -> Vec<wire::Effect> {
        self.phrase.clear();
        self.finished = true;
        Vec::new()
    }

    fn event(&mut self, event: wire::WordsMakeEvent, ctx: &Ctx) -> Vec<wire::Effect> {
        use wire::words_make_event::Kind as K;
        match event.kind {
            Some(K::Dismissed(_)) => self.leave(),
            Some(K::Primary(_)) => self.primary(ctx),
            Some(K::Secondary(_)) => self.secondary(),
            // `restore` IS AN INTENT: the restore screen opens in this one's place.
            Some(K::Restore(_)) if self.phase == Phase::RestoreFirst => {
                let open = effect(wire::effect::Kind::OpenRoute(wire::OpenRoute {
                    route: Some(super::routes::restore_held()),
                }));
                let mut effects = self.leave();
                effects.push(open);
                effects
            }
            Some(K::MakeNew(_)) if self.phase == Phase::RestoreFirst => {
                self.phase = Phase::Checking;
                self.own = true;
                self.mint(ctx)
            }
            _ => Vec::new(),
        }
    }
}

impl Screen for Make {
    fn update(&mut self, event: wire::ScreenEvent, ctx: &Ctx) -> Vec<wire::Effect> {
        if self.finished {
            return Vec::new();
        }
        match event.kind {
            Some(E::Appeared(_)) if !self.started => {
                self.started = true;
                self.phase = Phase::Checking;
                self.begin(Job::assess(), ctx)
            }
            Some(E::EffectResult(result)) => self.answered(&result, ctx),
            Some(E::WordsMake(event)) => self.event(event, ctx),
            _ => Vec::new(),
        }
    }

    fn view(&self, ctx: &Ctx) -> wire::ViewState {
        wire::ViewState {
            kind: Some(wire::view_state::Kind::WordsMake(self.render(ctx.locale()))),
            ..wire::ViewState::default()
        }
    }
}

impl Make {
    /// Every word the screen says, for the phase.
    fn render(&self, locale: Locale) -> wire::WordsMakeState {
        let phase = self.phase;
        let title = match phase {
            Phase::Failed => words::failed_title(locale),
            Phase::RestoreFirst => words::restore_first_title(locale),
            _ => words::making_title(locale),
        };
        let body = match phase {
            Phase::RestoreFirst => words::restore_first_body(locale),
            Phase::Making | Phase::Checking => words::making_body(locale),
            Phase::Failed | Phase::Unspecified => String::new(),
        };
        let primary = match phase {
            Phase::Failed if self.retry == Retry::None => words::done(locale),
            Phase::Failed => words::try_again(locale),
            _ => String::new(),
        };
        let secondary = match phase {
            Phase::RestoreFirst => words::cancel(locale),
            Phase::Failed if self.retry != Retry::None => words::cancel(locale),
            _ => String::new(),
        };
        let enabled = !primary.is_empty();
        let accessibility = [title.as_str(), self.notice.as_str()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(". ");
        wire::WordsMakeState {
            phase: phase as i32,
            title,
            body,
            primary_label: primary,
            primary_enabled: enabled,
            secondary_label: secondary,
            notice: self.notice.clone(),
            restore_label: if phase == Phase::RestoreFirst {
                words::restore_first_action(locale)
            } else {
                String::new()
            },
            make_new_label: if phase == Phase::RestoreFirst {
                words::restore_first_new_action(locale)
            } else {
                String::new()
            },
            accessibility_label: accessibility,
            finished: self.finished,
        }
    }
}
