//! SHOW THE RECOVERY KEY AGAIN (`words.show`; #1047 E4, Q-1047-19).
//!
//! The words are kept in this phone's device-only store beside the seed. The page raises the
//! phone's own owner check as it opens (the row was already the ask, #1301), reads them only after
//! it passed (the generic `OwnerCheck` effect, the posture Locker's unlock has, Q-1047-12) and holds
//! them only while PHASE_SHOW is up. Done, a dismissal, the app leaving the
//! foreground and leaving the screen all drop them.
//!
//! **A COPY IS A FILE** the member puts where they choose, after one warning (#1301): the words
//! never go to a share sheet, where they would be text in a message or a note. A phone whose seed arrived
//! through the synchronised keychain has no words, and says so rather than
//! showing an empty grid.
//!
//! **Whose words** follows the vault in front: one kept on its own words
//! (R-1047-E18) shows ITS words; any other shows the member's.

use std::fmt;

use centraid_api_proto::core_v1 as wire;
use wire::screen_event::Kind as E;
use wire::words_show_state::Phase;

use super::enrollment::{Env, Job, Out, Progress, Runner};
use super::keeper::{Absent, Keeper, KeeperSlot};
use super::secrets::{VaultSecrets, WORDS};
use crate::backup::key::KeyCustody;
use crate::kit::owner::{Answer, Leaving, NoPasscode, OwnerGate};
use crate::screen::{Ctx, Screen};
use crate::strings::{Locale, custody as words};

#[must_use]
pub fn build(
    secrets: &VaultSecrets,
    keeper: &KeeperSlot,
    _route: &wire::Route,
) -> Option<Box<dyn Screen>> {
    Some(Box::new(Show::new(secrets.clone(), keeper.clone())))
}

/// `words.show`'s machine. **Redacted**: `words` are the member's words.
pub struct Show {
    secrets: VaultSecrets,
    keeper: KeeperSlot,
    runner: Runner,
    phase: Phase,
    finished: bool,
    /// The owner check; no passcode refuses (the words are the vault's key).
    gate: OwnerGate,
    check_effect_id: Option<u64>,
    at_passcode_screen: bool,
    /// The claim of a saved copy is being recorded; the screen closes once it is.
    saving: bool,
    words: Vec<String>,
    /// NONE_HERE: a seed is held (it came by sync), so the sentence says where
    /// the words are.
    seed_held: bool,
    /// The entry the vault in front is kept on, when it is on its own words (R-1047-E18).
    own: Option<String>,
    failure: Option<Failure>,
    opened: bool,
    /// The warning before the file saver is up.
    warning: bool,
    /// The phone's file saver holds the copy, and its answer is still to come.
    filing: bool,
    /// The platform's reading of its synchronised store; `None` before it says.
    synced: Option<wire::SyncedSecretsStatus>,
}

#[derive(Clone, Copy)]
enum Failure {
    NoPasscode,
    Verification,
    Store,
    File,
}

impl fmt::Debug for Show {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Show(phase={:?}, <redacted>)", self.phase)
    }
}

fn effect(kind: wire::effect::Kind) -> wire::Effect {
    wire::Effect { kind: Some(kind) }
}

impl Show {
    fn new(secrets: VaultSecrets, keeper: KeeperSlot) -> Self {
        Self {
            secrets,
            keeper,
            runner: Runner::default(),
            phase: Phase::Ask,
            finished: false,
            gate: OwnerGate::default(),
            check_effect_id: None,
            at_passcode_screen: false,
            saving: false,
            words: Vec::new(),
            seed_held: false,
            own: None,
            failure: None,
            opened: false,
            warning: false,
            filing: false,
            synced: None,
        }
    }

    /// Whether the words are held right now. For the tests; never the words.
    #[must_use]
    pub fn holds_words(&self) -> bool {
        !self.words.is_empty()
    }

    fn ask(&mut self, locale: Locale) -> Vec<wire::Effect> {
        self.failure = None;
        self.check_effect_id = None;
        self.gate.begin(locale, Leaving::Reveal)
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

    fn progressed(&mut self, progress: Progress, ctx: &Ctx) -> Vec<wire::Effect> {
        let mut effects = progress.effects;
        if matches!(progress.out, Some(Out::Done)) && !self.finished {
            if self.saving {
                self.close();
                ctx.post(
                    crate::backup::HOME,
                    wire::ScreenEvent {
                        kind: Some(wire::screen_event::Kind::BackupHome(
                            wire::BackupHomeEvent {
                                kind: Some(wire::backup_home_event::Kind::Retry(
                                    wire::backup_home_event::Retry {},
                                )),
                            },
                        )),
                    },
                );
            } else {
                self.loaded();
                effects.extend(self.probe());
            }
        }
        effects
    }

    /// The stores are read: show what the vault in front keeps, or say there is
    /// nothing to show.
    fn loaded(&mut self) {
        if self.phase != Phase::Loading {
            return;
        }
        let front = self.keeper.get().and_then(|keeper| keeper.foreground());
        let own = front.and_then(|front| self.secrets.own_seed_of(&front.vault_id));
        let (words, seed_held) = match &own {
            Some(own) => (
                self.secrets.own_words(own),
                self.secrets.own_seed(own).is_some(),
            ),
            None => (self.secrets.words(), self.secrets.seed().is_some()),
        };
        if !self.secrets.device_loaded() || (words.is_none() && !self.secrets.loaded()) {
            self.phase = Phase::Ask;
            self.failure = Some(Failure::Store);
            return;
        }
        self.own = own;
        match words {
            Some(words) if words.len() == WORDS => {
                self.phase = Phase::Show;
                self.words = words;
            }
            _ => {
                self.phase = Phase::NoneHere;
                self.seed_held = seed_held;
            }
        }
    }

    /// Only a synchronised key's place depends on the platform's store, so only then is it asked,
    /// and once.
    fn probe(&self) -> Option<wire::Effect> {
        (self.phase == Phase::Show && self.synced.is_none() && self.secrets.key_synced())
            .then(|| effect(wire::effect::Kind::SyncedProbe(wire::SyncedSecretsProbe {})))
    }

    /// Leave, and drop the words.
    fn close(&mut self) {
        self.words.clear();
        self.finished = true;
    }

    fn checked(&mut self, result: &wire::EffectResult, ctx: &Ctx) -> Vec<wire::Effect> {
        use wire::effect_result::Outcome;
        if self.check_effect_id != Some(result.effect_id) {
            return Vec::new();
        }
        let checked = match &result.outcome {
            Some(Outcome::OwnerChecked(checked)) => *checked,
            Some(Outcome::Failed(_)) => wire::OwnerChecked {
                outcome: wire::owner_checked::Outcome::Failed as i32,
                ..Default::default()
            },
            _ => return Vec::new(),
        };
        let unavailable = checked.outcome == wire::owner_checked::Outcome::Unavailable as i32;
        match self.gate.answer(ctx.locale(), NoPasscode::Refuse, &checked) {
            // THE WORDS ARE READ ONLY AFTER THE PHONE SAID IT IS ITS OWNER.
            Some(Answer::Passed | Answer::PassedUnprotected(_)) => {
                self.phase = Phase::Loading;
                if self.at_passcode_screen {
                    Vec::new()
                } else {
                    self.begin(Job::reload(), ctx)
                }
            }
            // A CANCELLED CHECK IS A NO: the explanation it came from stays, with
            // why the key is still hidden and the key to ask again.
            Some(Answer::Cancelled) => {
                self.failure = Some(Failure::Verification);
                Vec::new()
            }
            // Any other failure draws ASK with why, and a primary to try again.
            Some(Answer::Refused(_)) => {
                self.failure = Some(if unavailable {
                    Failure::NoPasscode
                } else {
                    Failure::Verification
                });
                Vec::new()
            }
            None => Vec::new(),
        }
    }

    /// THE MEMBER HAS THIS KEY SAVED: that quiets the Backup tab's warning (R-ONBOARD-10). The words
    /// are dropped at once; the screen closes once the claim is recorded.
    fn saved(&mut self, ctx: &Ctx) -> Vec<wire::Effect> {
        self.words.clear();
        self.phase = Phase::Loading;
        self.saving = true;
        self.begin(
            Job::write(vec![VaultSecrets::mark_saved_for(self.own.as_deref())]),
            ctx,
        )
    }

    /// The file's text: what it is, the words numbered as they are typed back, and the warning.
    fn copy(&self, locale: Locale) -> String {
        let numbered: Vec<String> = self
            .words
            .iter()
            .enumerate()
            .map(|(at, word)| format!("{} {word}", at + 1))
            .collect();
        format!(
            "{}\n\n{}\n\n{}\n",
            self.title(locale),
            numbered.join("\n"),
            words::save_warn_body(locale)
        )
    }

    /// What the file saver came to. The words may be gone by now: Android's saver covers the app.
    fn filed(&mut self, result: &wire::EffectResult, ctx: &Ctx) -> Vec<wire::Effect> {
        use wire::effect_result::Outcome;
        self.filing = false;
        match &result.outcome {
            Some(Outcome::Done(_)) => return self.saved(ctx),
            Some(Outcome::Failed(failed)) if failed.cancelled => {}
            _ => self.failure = Some(Failure::File),
        }
        if self.words.is_empty() {
            self.phase = Phase::Ask;
        }
        Vec::new()
    }

    fn event(&mut self, event: wire::WordsShowEvent, ctx: &Ctx) -> Vec<wire::Effect> {
        use wire::words_show_event::Kind as K;
        match event.kind {
            Some(K::Dismissed(_) | K::Secondary(_)) => {
                self.close();
                Vec::new()
            }
            Some(K::Primary(_)) if self.phase == Phase::Show => self.saved(ctx),
            Some(K::Primary(_)) if self.phase == Phase::Ask && !self.gate.asking() => {
                self.ask(ctx.locale())
            }
            Some(K::Primary(_)) if self.phase != Phase::Ask && self.phase != Phase::Loading => {
                self.close();
                Vec::new()
            }
            Some(K::SaveCopy(_)) if self.phase == Phase::Show && !self.filing => {
                self.failure = None;
                self.warning = true;
                Vec::new()
            }
            Some(K::SaveConfirmed(_)) if self.warning && self.phase == Phase::Show => {
                self.warning = false;
                self.filing = true;
                vec![effect(wire::effect::Kind::SaveFile(wire::SaveFile {
                    name: words::save_file_name(ctx.locale()),
                    media_type: "text/plain".to_owned(),
                    content: self.copy(ctx.locale()).into_bytes(),
                }))]
            }
            Some(K::SaveCancelled(_)) => {
                self.warning = false;
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn title(&self, locale: Locale) -> String {
        match self.phase {
            Phase::NoneHere => words::show_again_none_title(locale),
            _ => words::show_again_title(locale),
        }
    }

    fn render(&self, ctx: &Ctx) -> wire::WordsShowState {
        let locale = ctx.locale();
        let phase = self.phase;
        let show = phase == Phase::Show && !self.finished;
        let title = self.title(locale);
        let body = match phase {
            Phase::Ask => words::show_again_ask_body(locale),
            Phase::Show => words::show_again_body(locale),
            Phase::NoneHere if self.seed_held => words::show_again_none_synced(locale),
            Phase::NoneHere => words::show_again_none(locale),
            _ => String::new(),
        };
        let primary = match phase {
            Phase::Ask if self.gate.asking() => String::new(),
            Phase::Ask => words::show_again_primary(locale),
            Phase::Show => words::show_again_saved(locale),
            Phase::NoneHere => words::done(locale),
            _ => String::new(),
        };
        let notice = match self.failure {
            Some(Failure::NoPasscode) => words::show_again_no_passcode(locale),
            Some(Failure::Verification) => words::show_again_verify_failed(locale),
            Some(Failure::Store) => words::read_key_failed(locale),
            Some(Failure::File) => words::save_file_failed(locale),
            None => String::new(),
        };
        wire::WordsShowState {
            groups: if show {
                super::word_groups(locale, &self.words)
            } else {
                Vec::new()
            },
            phase: phase as i32,
            secure: show,
            words: if show {
                super::word_cells(locale, &self.words)
            } else {
                Vec::new()
            },
            primary_label: primary,
            secondary_label: if matches!(phase, Phase::Ask | Phase::Loading | Phase::Show) {
                words::cancel(locale)
            } else {
                String::new()
            },
            accessibility_label: if show {
                words::show_a11y(locale)
            } else {
                [title.as_str(), notice.as_str()]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(". ")
            },
            beside_words: if show {
                KeyCustody::read(locale, &self.secrets, ctx.platform(), self.synced.as_ref())
                    .beside_words
            } else {
                String::new()
            },
            save_label: if show {
                words::save_label(locale)
            } else {
                String::new()
            },
            save_confirm: (show && self.warning).then(|| wire::Confirm {
                title: words::save_warn_title(locale),
                body: words::save_warn_body(locale),
                confirm_label: words::save_warn_confirm(locale),
                ..Default::default()
            }),
            finished: self.finished,
            title,
            body,
            notice,
        }
    }
}

impl Screen for Show {
    fn effects_numbered(&mut self, ids: &[Option<u64>]) {
        if self.gate.asking() && self.check_effect_id.is_none() {
            self.check_effect_id = ids.first().copied().flatten();
        }
    }

    fn update(&mut self, event: wire::ScreenEvent, ctx: &Ctx) -> Vec<wire::Effect> {
        if self.finished {
            return Vec::new();
        }
        match event.kind {
            Some(E::Appeared(_)) if !self.opened => {
                self.opened = true;
                self.ask(ctx.locale())
            }
            Some(E::EffectResult(result)) => {
                if let Some(wire::effect_result::Outcome::SyncedStatus(status)) = result.outcome {
                    self.synced = Some(status);
                    return Vec::new();
                }
                if self.gate.asking() {
                    return self.checked(&result, ctx);
                }
                if self.filing {
                    return self.filed(&result, ctx);
                }
                let keeper = self.keeper.get();
                let absent = Absent;
                let keeper: &dyn Keeper = keeper.as_deref().unwrap_or(&absent);
                let env = Env {
                    ctx,
                    secrets: &self.secrets,
                    keeper,
                };
                match self.runner.answered(&result, &env) {
                    Some(progress) => self.progressed(progress, ctx),
                    None => Vec::new(),
                }
            }
            Some(E::Lifecycle(lifecycle)) if lifecycle.foreground => {
                if std::mem::take(&mut self.at_passcode_screen) && self.phase == Phase::Loading {
                    return self.begin(Job::reload(), ctx);
                }
                Vec::new()
            }
            Some(E::Lifecycle(lifecycle))
                if self.gate.asking()
                    && lifecycle.owner_check_effect_id != 0
                    && self.check_effect_id == Some(lifecycle.owner_check_effect_id) =>
            {
                self.at_passcode_screen = true;
                Vec::new()
            }
            // THE WORDS ARE DROPPED the moment the app leaves the foreground.
            Some(E::Lifecycle(_)) if self.filing => {
                self.words.clear();
                self.phase = Phase::Loading;
                Vec::new()
            }
            Some(E::Lifecycle(_)) => {
                self.close();
                self.gate.cancel()
            }
            Some(E::Left(_)) => {
                self.words.clear();
                self.gate.cancel()
            }
            Some(E::WordsShow(event)) => self.event(event, ctx),
            _ => Vec::new(),
        }
    }

    fn view(&self, ctx: &Ctx) -> wire::ViewState {
        wire::ViewState {
            kind: Some(wire::view_state::Kind::WordsShow(self.render(ctx))),
            ..wire::ViewState::default()
        }
    }
}
