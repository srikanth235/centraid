//! THE ORDER THE 24 WORDS ARE KEPT IN (#1047 E1, R-1047-E1...E5), as sagas.
//!
//! Each flow below has one order that is right and several that lose a member's
//! vaults. A flow is a [`Job`]: a state machine that asks the shell for one
//! thing at a time ([`Ask`]: a secret batch, the synchronised-store probe, or
//! a restore) and takes the answer ([`Reply`]) as input. The shell keeps bytes;
//! every decision is here. A [`Runner`] drives one job for a screen and folds
//! each secret answer into the shared cache before the job reads it.
//!
//! * **Making a vault** ([`Job::keep`], then [`Job::make`]): the words are
//!   minted, THEN their seed is stored and settled, THEN the vault
//!   is founded at the next index, keyed from its first commit. A crash between
//!   the store and the found leaves a phone that makes its vault from the same
//!   words next time.
//! * **Restoring** ([`Job::restore`]): the words are judged and seeded BEFORE
//!   the gateway is dialled; a phone already holding different words for vaults
//!   it keys treats them as a vault on its own words; the seed is stored only
//!   once the gateway brought something back; then each vault is held at the
//!   index the restore found it at.
//! * **Re-keying** ([`Job::rekey`], Locker's wall): the words are seeded,
//!   checked against any seed already here, stored, and every vault with a
//!   recorded index is reopened keyed. No gateway, and no index is ever guessed.
//! * **Restoring from the seed this phone already holds** ([`Job::held`],
//!   Q-1047-18): a seed that arrived through the synchronised keychain restores
//!   exactly what its words would. Nothing new is stored; the seed is settled
//!   once the gateway brought something back.
//! * **Restoring a vault that is not the one here** (#1301): it takes that one's place, which is
//!   removed. [`Job::replacing`] carries the member's yes, for the one restore it answers; the core
//!   judges the vault here again right before the claim ([`Restored::Here`]). A step that fails
//!   after the claim gives the restored vault up ([`Keeper::take_back`]) and the vault here stays.
//! * **A vault on its own words** ([`Job::keep_own`], then [`Job::make`] with
//!   its entry, R-1047-E18): the seed is kept under an entry of its own, never
//!   the member's slot, before the vault is founded on it at index 0.
//!
//! **The words are kept beside the seed** (Q-1047-19): whenever this phone
//! stores a seed from words it keeps the words device-only too, so Settings can
//! show them again. A job holds the words only until it is done.
//!
//! **Every job begins by reading the shell's stores again**: the cache is only
//! what the shell last said, and the shelf may have recorded an index since.

use std::fmt;

use centraid_api_proto::core_v1 as wire;

use super::door::{self, RestoreAnswer, RestoreRefusal, Source};
use super::keeper::{Found, Keeper, Restored as HeldAt};
use super::secrets::{self, OwnSeedWrite, SeedWrite, VaultSecrets, WORDS};
use crate::screen::Ctx;
use crate::strings::custody as words;

/// Why words were not kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    NotAPhrase,
    DifferentWords,
    StoreUnavailable,
    StoreRefused,
}

/// What this phone holds before the make-vault flow starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    Unavailable,
    /// No seed: mint the words.
    NoSeed,
    /// A seed this phone may make vaults from: no words, the next index.
    Settled,
    /// A seed that arrived from elsewhere, with no record of its indices:
    /// restore first.
    Unsettled,
}

/// What assessing a phone found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Assessed {
    pub standing: Standing,
    /// Whether a vault is already on the phone.
    pub holds_a_vault: bool,
}

/// What a restore came to.
#[derive(Clone, PartialEq)]
pub enum Restored {
    Done {
        answer: Box<RestoreAnswer>,
        added: usize,
        /// Vaults on their own words (R-1047-E18) whose key came back and for
        /// which the backup device held nothing, by name.
        missing: Vec<String>,
    },
    Unreachable,
    /// The device does not take the code given.
    WrongCode,
    /// No device was found by the code typed.
    CodeNotFound,
    /// This phone's copy holds changes the backup does not. Nothing replaced.
    NewerHere,
    /// The gateway answered and holds nothing for these words. Nothing stored.
    NothingHeld,
    /// The gateway would not grant this phone the vault. Nothing stored.
    NotTaken,
    /// What the gateway sent did not pass this phone's check (#1047 R3).
    DidNotCheck,
    /// The newest backup would not open and an older one does: offered, nothing restored.
    Offer(Vec<door::OfferAt>),
    /// The restore cannot prove it holds the newest backup: asked, nothing restored (#1191, E8).
    Unproven(Vec<door::UnprovenAt>),
    /// This phone's copy holds changes no backup has and the restore would replace it: asked,
    /// nothing restored or claimed (#1301).
    Unsent(Vec<door::UnsentAt>),
    /// The backup is of another vault than the one here, which has to give way: the member is asked,
    /// or stopped. Nothing restored or claimed (#1301).
    Here(Box<wire::VaultHere>),
    /// A vault's claim landed (the old phone is stopped) but keeping it on this phone failed:
    /// nothing was kept, and restoring again finishes it.
    Unfinished(String),
    /// No backup the device holds opens in this version. Nothing stored.
    CantOpen,
    /// A newer Centraid made the backup: update, then restore. Nothing stored.
    NewerBuild,
    Refused(Refusal),
}

impl fmt::Debug for Restored {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Done { added, missing, .. } => {
                write!(f, "Done(added={added}, missing={})", missing.len())
            }
            Self::Unreachable => f.write_str("Unreachable"),
            Self::WrongCode => f.write_str("WrongCode"),
            Self::CodeNotFound => f.write_str("CodeNotFound"),
            Self::NewerHere => f.write_str("NewerHere"),
            Self::NothingHeld => f.write_str("NothingHeld"),
            Self::NotTaken => f.write_str("NotTaken"),
            Self::Unfinished(_) => f.write_str("Unfinished"),
            Self::DidNotCheck => f.write_str("DidNotCheck"),
            Self::Offer(offers) => write!(f, "Offer({})", offers.len()),
            Self::Unproven(newest) => write!(f, "Unproven({})", newest.len()),
            Self::Unsent(local) => write!(f, "Unsent({})", local.len()),
            Self::Here(here) => write!(f, "Here(stop={})", here.stop),
            Self::CantOpen => f.write_str("CantOpen"),
            Self::NewerBuild => f.write_str("NewerBuild"),
            Self::Refused(why) => write!(f, "Refused({why:?})"),
        }
    }
}

/// What a re-key came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rekeyed {
    Done(usize),
    /// No vault on this phone has an index recorded: only a restore can key them.
    NoneToKey,
    Refused(Refusal),
}

/// What a finished job answers.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    Assessed(Assessed),
    Kept(Option<Refusal>),
    OwnKept(Result<String, Refusal>),
    Made(Found),
    Restored(Restored),
    Rekeyed(Rekeyed),
    /// A job with no answer (a reload, a write) is finished.
    Done,
}

/// The one thing a job asks the shell for next.
pub enum Ask {
    Secrets(Vec<wire::SecretOp>),
    Restore(wire::RestoreRequest),
}

/// The shell's answer to an [`Ask`].
pub enum Reply {
    Secrets(Vec<wire::SecretAnswer>),
    Restored(Result<RestoreAnswer, RestoreRefusal>),
}

enum Step<T> {
    Ask(Ask),
    Done(T),
}

/// What a job reads while it decides.
pub struct Env<'a, 'b> {
    pub ctx: &'a Ctx<'b>,
    pub secrets: &'a VaultSecrets,
    pub keeper: &'a dyn Keeper,
}

fn secrets_of(reply: Option<Reply>) -> Vec<wire::SecretAnswer> {
    match reply {
        Some(Reply::Secrets(answers)) => answers,
        _ => Vec::new(),
    }
}

/// The 24 words as the machinery wants them: trimmed and lowercased. `None`
/// when they are not 24 lowercase list-shaped words (the words write is then
/// skipped, as a refused write is: it costs only the Settings screen).
fn clean_words(typed: &[String]) -> Option<Vec<String>> {
    let cleaned: Vec<String> = typed.iter().map(|w| w.trim().to_lowercase()).collect();
    (cleaned.len() == WORDS
        && cleaned
            .iter()
            .all(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_lowercase())))
    .then_some(cleaned)
}

fn stopped(because: RestoreRefusal) -> Restored {
    match because {
        RestoreRefusal::Unreachable => Restored::Unreachable,
        RestoreRefusal::WrongCode => Restored::WrongCode,
        RestoreRefusal::CodeNotFound => Restored::CodeNotFound,
        RestoreRefusal::NotTaken => Restored::NotTaken,
        RestoreRefusal::DidNotCheck => Restored::DidNotCheck,
        RestoreRefusal::CantOpen => Restored::CantOpen,
        RestoreRefusal::NewerBuild => Restored::NewerBuild,
    }
}

/// A DIFFERENT SEED IS ALREADY HERE AND THIS PHONE'S VAULTS OPEN WITH IT.
/// Replacing it would reopen them under keys they were never sealed with.
fn conflicts(secrets: &VaultSecrets, seed: &str) -> bool {
    secrets
        .seed()
        .is_some_and(|held| held != seed && secrets.any_vault_index())
}

fn held_at(answer: &RestoreAnswer) -> Vec<HeldAt> {
    answer
        .vaults
        .iter()
        .map(|vault| HeldAt {
            path: vault.path.clone(),
            index: vault.index,
            own: vault.own.clone(),
        })
        .collect()
}

/// Persist and read back every restored key mapping before adoption can change
/// the foreground and close the initiating words screen.
#[derive(Default)]
struct Adoption {
    at: usize,
    stage: AdoptionStage,
    writes: Vec<wire::SecretOp>,
}

#[derive(Default)]
enum AdoptionStage {
    #[default]
    Prepare,
    Written,
    ReadBack,
    Commit,
}

impl Adoption {
    fn step(
        &mut self,
        env: &Env,
        answer: &RestoreAnswer,
        reply: Option<Reply>,
    ) -> Step<Result<usize, Refusal>> {
        let mut reply = reply;
        loop {
            match self.stage {
                AdoptionStage::Prepare => {
                    let Some(vault) = answer.vaults.get(self.at) else {
                        self.stage = AdoptionStage::Commit;
                        continue;
                    };
                    let restored = HeldAt {
                        path: vault.path.clone(),
                        index: vault.index,
                        own: vault.own.clone(),
                    };
                    let Some(writes) = env.keeper.prepare_restored(&restored) else {
                        return Step::Done(Err(Refusal::StoreRefused));
                    };
                    self.writes = writes;
                    // THE TOKENS THE CLAIMS MINTED go to the device store with the key metadata and
                    // are read back with it, before the vault is opened and handed them (E12).
                    let minted: Vec<wire::GatewayToken> = answer
                        .tokens
                        .iter()
                        .filter(|minted| minted.path == vault.path)
                        .map(|minted| wire::GatewayToken {
                            vault_id: minted.vault_id.clone(),
                            gateway_id: minted.gateway_id.clone(),
                            token: minted.token.clone(),
                        })
                        .collect();
                    self.writes.extend(env.secrets.token_writes(&minted));
                    if self.writes.is_empty() {
                        self.at += 1;
                        continue;
                    }
                    self.stage = AdoptionStage::Written;
                    return Step::Ask(Ask::Secrets(self.writes.clone()));
                }
                AdoptionStage::Written => {
                    let answers = secrets_of(reply.take());
                    if answers.len() != self.writes.len() || answers.iter().any(|answer| !answer.ok)
                    {
                        return Step::Done(Err(Refusal::StoreRefused));
                    }
                    self.stage = AdoptionStage::ReadBack;
                    return Step::Ask(Ask::Secrets(
                        self.writes
                            .iter()
                            .map(|op| wire::SecretOp {
                                store: op.store,
                                op: wire::secret_op::Op::Get as i32,
                                key: op.key.clone(),
                                ..Default::default()
                            })
                            .collect(),
                    ));
                }
                AdoptionStage::ReadBack => {
                    let answers = secrets_of(reply.take());
                    let confirmed = answers.len() == self.writes.len()
                        && self.writes.iter().zip(&answers).all(|(written, read)| {
                            read.ok
                                && if written.value.is_empty() {
                                    !read.found
                                } else {
                                    read.found && read.value == written.value
                                }
                        });
                    if !confirmed {
                        return Step::Done(Err(Refusal::StoreRefused));
                    }
                    self.at += 1;
                    self.stage = AdoptionStage::Prepare;
                }
                AdoptionStage::Commit => {
                    if answer.vaults.iter().any(|vault| {
                        env.secrets
                            .seed_for(&super::secrets::VaultKey {
                                index: vault.index,
                                own: vault.own.clone(),
                            })
                            .is_none()
                    }) {
                        return Step::Done(Err(Refusal::StoreRefused));
                    }
                    let adopted = env.keeper.adopt_restored(&held_at(answer));
                    // Preparation and readback must cover the complete commit. A
                    // foreground change cannot carry another unacknowledged batch.
                    if !adopted.writes.is_empty() {
                        return Step::Done(Err(Refusal::StoreRefused));
                    }
                    return Step::Done(Ok(adopted.value));
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Storing a seed
// ---------------------------------------------------------------------------

/// STORE A SEED AND SETTLE IT: the synchronised write (falling back to this
/// phone when the platform will not take it), the read-back, then the words
/// beside it, the claim of a saved copy, and the settling.
struct Store {
    seed: String,
    words: Vec<String>,
    sync: bool,
    saved: bool,
    write: Option<SeedWrite>,
    stage: StoreStage,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StoreStage {
    Start,
    First,
    Second,
    Final,
}

impl Store {
    fn new(seed: String, words: Vec<String>, sync: bool, saved: bool) -> Self {
        Self {
            seed,
            words,
            sync,
            saved,
            write: None,
            stage: StoreStage::Start,
        }
    }

    fn step(&mut self, env: &Env, reply: Option<Reply>) -> Step<Result<(), Refusal>> {
        let mut reply = reply;
        loop {
            match self.stage {
                StoreStage::Start => {
                    let write = VaultSecrets::remember_seed(&self.seed, self.sync);
                    let first = write.first();
                    self.write = Some(write);
                    self.stage = StoreStage::First;
                    return Step::Ask(Ask::Secrets(first));
                }
                StoreStage::First => {
                    let answers = secrets_of(reply.take());
                    let second = self
                        .write
                        .as_ref()
                        .map(|write| write.second(&answers))
                        .unwrap_or_default();
                    self.stage = StoreStage::Second;
                    if !second.is_empty() {
                        return Step::Ask(Ask::Secrets(second));
                    }
                }
                StoreStage::Second => {
                    // `remember_seed` answers whether the platform SYNCHRONISES,
                    // not whether it stored: the cache holds what the platform
                    // said, and that is what says the seed is there.
                    if env.secrets.seed().as_deref() != Some(self.seed.as_str()) {
                        return Step::Done(Err(Refusal::StoreRefused));
                    }
                    // THE WORDS AFTER THE SEED (Q-1047-19): a phone that kept
                    // the seed and not the words still opens every vault; one
                    // that kept words for a seed it does not hold would show
                    // words that open nothing.
                    let mut ops = Vec::new();
                    if let Some(words) = clean_words(&self.words) {
                        ops.push(VaultSecrets::remember_words(&words));
                    }
                    if self.saved {
                        ops.push(VaultSecrets::mark_words_saved());
                    }
                    ops.push(VaultSecrets::settle_seed());
                    self.stage = StoreStage::Final;
                    return Step::Ask(Ask::Secrets(ops));
                }
                StoreStage::Final => return Step::Done(Ok(())),
            }
        }
    }
}

/// KEEP FRESH WORDS FOR ONE VAULT, before it is founded (R-1047-E18): the seed
/// under an entry of its own, and the words beside it, device-only.
struct KeepOwn {
    words: Vec<String>,
    label: String,
    sync: bool,
    /// The member typed these words, so they have a copy.
    saved: bool,
    id: String,
    seed: String,
    write: Option<OwnSeedWrite>,
    stage: OwnStage,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OwnStage {
    Start,
    First,
    Second,
    Forgetting,
    Words,
}

impl KeepOwn {
    fn new(words: Vec<String>, label: String, sync: bool, saved: bool) -> Self {
        Self {
            words,
            label,
            sync,
            saved,
            id: String::new(),
            seed: String::new(),
            write: None,
            stage: OwnStage::Start,
        }
    }

    fn step(&mut self, env: &Env, reply: Option<Reply>) -> Step<Result<String, Refusal>> {
        let mut reply = reply;
        loop {
            match self.stage {
                OwnStage::Start => {
                    let Some(seed) = door::seed(env.ctx, &self.words) else {
                        return Step::Done(Err(Refusal::NotAPhrase));
                    };
                    self.id = VaultSecrets::fresh_entry_id();
                    let write = env
                        .secrets
                        .keep_own_seed(&self.id, &seed, &self.label, self.sync);
                    self.seed = seed;
                    let first = write.first();
                    self.write = Some(write);
                    self.stage = OwnStage::First;
                    if !first.is_empty() {
                        return Step::Ask(Ask::Secrets(first));
                    }
                }
                OwnStage::First => {
                    let answers = secrets_of(reply.take());
                    let second = self
                        .write
                        .as_ref()
                        .map(|write| write.second(&answers))
                        .unwrap_or_default();
                    self.stage = OwnStage::Second;
                    if !second.is_empty() {
                        return Step::Ask(Ask::Secrets(second));
                    }
                }
                OwnStage::Second => {
                    if env.secrets.own_seed(&self.id).as_deref() != Some(self.seed.as_str()) {
                        self.stage = OwnStage::Forgetting;
                        return Step::Ask(Ask::Secrets(env.secrets.forget_own_seed(&self.id)));
                    }
                    self.stage = OwnStage::Words;
                    if let Some(words) = clean_words(&self.words) {
                        let mut ops = vec![VaultSecrets::remember_own_words(&self.id, &words)];
                        if self.saved {
                            ops.push(VaultSecrets::mark_saved_for(Some(&self.id)));
                        }
                        return Step::Ask(Ask::Secrets(ops));
                    }
                }
                OwnStage::Forgetting => return Step::Done(Err(Refusal::StoreRefused)),
                OwnStage::Words => return Step::Done(Ok(self.id.clone())),
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The jobs
// ---------------------------------------------------------------------------

/// One flow, and where it has got to. **Redacted**: a job holds the member's
/// words until it is done.
pub struct Job(Flow);

impl fmt::Debug for Job {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Job(<redacted>)")
    }
}

enum Flow {
    Assess(Assess),
    Keep(Keep),
    KeepOwn(KeepOwnJob),
    Make(Make),
    Restore(Box<RestoreJob>),
    Held(Box<Held>),
    Rekey(RekeyJob),
    Reload(bool),
    Write(Option<Vec<wire::SecretOp>>),
}

impl Job {
    /// Read what this phone holds: the seed and whether a vault is here.
    #[must_use]
    pub fn assess() -> Self {
        Self(Flow::Assess(Assess::default()))
    }

    /// Store fresh `words`' seed and settle it. Nobody has seen them, so nothing is claimed saved.
    #[must_use]
    pub fn keep(words: Vec<String>, sync: bool) -> Self {
        Self(Flow::Keep(Keep {
            words,
            sync,
            store: None,
        }))
    }

    /// Keep fresh words for one vault under an entry of its own.
    #[must_use]
    pub fn keep_own(words: Vec<String>, label: &str) -> Self {
        Self(Flow::KeepOwn(KeepOwnJob {
            inner: KeepOwn::new(words, label.to_owned(), true, false),
        }))
    }

    /// Found a vault at the next index, or on entry `own`'s seed; the seed is
    /// already stored. A vault on its own key is recorded as STILL TO BE FILED
    /// in the main vault's Locker (R-ONBOARD-10): the core seals a Locker
    /// secret only while that Locker is unlocked, so `filing` files it on the
    /// member's next unlock there.
    #[must_use]
    pub fn make(own: Option<String>, name: Option<&str>) -> Self {
        let name = name
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned);
        Self(Flow::Make(Make {
            own,
            name,
            found: None,
        }))
    }

    /// Bring this member's vaults back from `words`.
    #[must_use]
    pub fn restore(words: Vec<String>, payload: &str) -> Self {
        Self::restoring(words, payload, false, false)
    }

    /// [`Self::restore`] after the member said yes to the older backup it offered.
    #[must_use]
    pub fn restore_older(words: Vec<String>, payload: &str) -> Self {
        Self::restoring(words, payload, true, false)
    }

    /// [`Self::restore`] after the member said yes to the newest backup found, which the restore
    /// could not prove is the newest.
    #[must_use]
    pub fn restore_unproven(words: Vec<String>, payload: &str) -> Self {
        Self::restoring(words, payload, false, true)
    }

    /// The member's "Replace anyway" for exactly what the stop showed: carried by this one job
    /// only, so a retry is built without it and asks again.
    pub fn with_unsent_permission(mut self, permission: Vec<wire::UnsentConsent>) -> Self {
        match &mut self.0 {
            Flow::Restore(job) => job.replace_unsent = permission,
            Flow::Held(job) => job.replace_unsent = permission,
            _ => {}
        }
        self
    }

    /// The member's "Replace and restore": the vault here with this id may be removed for the one
    /// this job brings back. Carried by this one job only.
    #[must_use]
    pub fn replacing(mut self, vault_id: &str) -> Self {
        match &mut self.0 {
            Flow::Restore(job) => vault_id.clone_into(&mut job.replace_here),
            Flow::Held(job) => vault_id.clone_into(&mut job.replace_here),
            _ => {}
        }
        self
    }

    /// What a restore carries of the member's answers.
    #[cfg(test)]
    pub(super) fn answers(&self) -> wire::RestoreRequest {
        let (use_older, confirm_unproven, consents, replace_unsent, replace_here) = match &self.0 {
            Flow::Restore(job) => (
                job.use_older,
                job.confirm_unproven,
                job.consents.clone(),
                job.replace_unsent.clone(),
                job.replace_here.clone(),
            ),
            Flow::Held(job) => (
                job.use_older,
                job.confirm_unproven,
                job.consents.clone(),
                job.replace_unsent.clone(),
                job.replace_here.clone(),
            ),
            _ => panic!("not a restore"),
        };
        wire::RestoreRequest {
            use_older,
            confirm_unproven,
            consents,
            replace_unsent,
            replace_here,
            ..Default::default()
        }
    }

    pub fn with_consents(mut self, consents: Vec<wire::RestoreConsent>) -> Self {
        match &mut self.0 {
            Flow::Restore(job) => job.consents = consents,
            Flow::Held(job) => job.consents = consents,
            _ => {}
        }
        self
    }

    fn restoring(
        words: Vec<String>,
        payload: &str,
        use_older: bool,
        confirm_unproven: bool,
    ) -> Self {
        Self(Flow::Restore(Box::new(RestoreJob {
            consents: Vec::new(),
            replace_unsent: Vec::new(),
            replace_here: String::new(),
            use_older,
            confirm_unproven,
            words,
            payload: payload.trim().to_owned(),
            stage: RestoreStage::Start,
            seed: String::new(),
            as_own: false,
            answer: RestoreAnswer::default(),
            store: None,
            own: None,
            held_as: None,
            adoption: Adoption::default(),
        })))
    }

    /// Bring them back from the seed already here, and each vault on its own
    /// words the keychain carried.
    #[must_use]
    pub fn held(payload: &str) -> Self {
        Self::holding(payload, false, false)
    }

    /// [`Self::held`] after the member said yes to the older backup it offered.
    #[must_use]
    pub fn held_older(payload: &str) -> Self {
        Self::holding(payload, true, false)
    }

    /// [`Self::held`] after the member said yes to a newest it could not prove.
    #[must_use]
    pub fn held_unproven(payload: &str) -> Self {
        Self::holding(payload, false, true)
    }

    fn holding(payload: &str, use_older: bool, confirm_unproven: bool) -> Self {
        Self(Flow::Held(Box::new(Held {
            consents: Vec::new(),
            replace_unsent: Vec::new(),
            replace_here: String::new(),
            use_older,
            confirm_unproven,
            asking: None,
            payload: payload.trim().to_owned(),
            stage: HeldStage::Start,
            targets: Vec::new(),
            at: 0,
            answers: Vec::new(),
            missing: Vec::new(),
            refusal: None,
            added: 0,
            adoption: Adoption::default(),
        })))
    }

    /// Hand the words back to this phone's vaults.
    #[must_use]
    pub fn rekey(words: Vec<String>) -> Self {
        Self(Flow::Rekey(RekeyJob {
            words,
            stage: RekeyStage::Start,
            store: None,
        }))
    }

    /// Read the shell's stores into the cache and finish.
    #[must_use]
    pub fn reload() -> Self {
        Self(Flow::Reload(false))
    }

    /// Perform `ops` and finish.
    #[must_use]
    pub fn write(ops: Vec<wire::SecretOp>) -> Self {
        Self(Flow::Write(Some(ops)))
    }

    fn step(&mut self, env: &Env, reply: Option<Reply>) -> Step<Out> {
        match &mut self.0 {
            Flow::Assess(job) => job.step(env),
            Flow::Keep(job) => job.step(env, reply),
            Flow::KeepOwn(job) => job.step(env, reply),
            Flow::Make(job) => job.step(env, reply),
            Flow::Restore(job) => job.step(env, reply),
            Flow::Held(job) => job.step(env, reply),
            Flow::Rekey(job) => job.step(env, reply),
            Flow::Reload(asked) => {
                if *asked {
                    Step::Done(Out::Done)
                } else {
                    *asked = true;
                    Step::Ask(Ask::Secrets(VaultSecrets::load_ops()))
                }
            }
            Flow::Write(ops) => match ops.take() {
                Some(ops) => Step::Ask(Ask::Secrets(ops)),
                None => Step::Done(Out::Done),
            },
        }
    }
}

#[derive(Default)]
struct Assess {
    asked: bool,
}

impl Assess {
    fn step(&mut self, env: &Env) -> Step<Out> {
        if !self.asked {
            self.asked = true;
            return Step::Ask(Ask::Secrets(VaultSecrets::load_ops()));
        }
        let standing = if !env.secrets.loaded() {
            Standing::Unavailable
        } else if env.secrets.seed().is_none() {
            Standing::NoSeed
        } else if env.secrets.seed_settled() {
            Standing::Settled
        } else {
            Standing::Unsettled
        };
        Step::Done(Out::Assessed(Assessed {
            standing,
            holds_a_vault: env.keeper.holds_a_vault(),
        }))
    }
}

struct Keep {
    words: Vec<String>,
    sync: bool,
    store: Option<Store>,
}

impl Keep {
    fn step(&mut self, env: &Env, reply: Option<Reply>) -> Step<Out> {
        if self.store.is_none() {
            let words: Vec<String> = self.words.iter().map(|w| w.trim().to_lowercase()).collect();
            let Some(seed) = door::seed(env.ctx, &words) else {
                return Step::Done(Out::Kept(Some(Refusal::NotAPhrase)));
            };
            self.store = Some(Store::new(seed, words, self.sync, false));
        }
        let Some(store) = self.store.as_mut() else {
            return Step::Done(Out::Kept(Some(Refusal::StoreRefused)));
        };
        match store.step(env, reply) {
            Step::Ask(ask) => Step::Ask(ask),
            Step::Done(Ok(())) => Step::Done(Out::Kept(None)),
            Step::Done(Err(why)) => Step::Done(Out::Kept(Some(why))),
        }
    }
}

struct KeepOwnJob {
    inner: KeepOwn,
}

impl KeepOwnJob {
    fn step(&mut self, env: &Env, reply: Option<Reply>) -> Step<Out> {
        match self.inner.step(env, reply) {
            Step::Ask(ask) => Step::Ask(ask),
            Step::Done(result) => Step::Done(Out::OwnKept(result)),
        }
    }
}

struct Make {
    own: Option<String>,
    name: Option<String>,
    found: Option<Found>,
}

impl Make {
    fn step(&mut self, env: &Env, _reply: Option<Reply>) -> Step<Out> {
        if let Some(found) = self.found.take() {
            return Step::Done(Out::Made(found));
        }
        let name = self
            .name
            .clone()
            .unwrap_or_else(|| words::default_vault_name(env.ctx.locale()));
        let done = env.keeper.found(self.own.as_deref(), &name);
        let mut ops = done.writes;
        if let (Some(own), Found::Made(vault_name)) = (&self.own, &done.value) {
            ops.push(env.secrets.add_pending_filing(own, vault_name));
        }
        // The shelf recorded the vault's index: read the stores again.
        ops.extend(VaultSecrets::load_ops());
        self.found = Some(done.value);
        Step::Ask(Ask::Secrets(ops))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RestoreStage {
    Start,
    Loaded,
    Asked,
    Storing,
    KeepingOwn,
    /// The phone already keeps these words' seed under an entry: the member has a copy of it.
    Marking,
    Adopted,
}

struct RestoreJob {
    consents: Vec<wire::RestoreConsent>,
    replace_unsent: Vec<wire::UnsentConsent>,
    replace_here: String,
    /// The member took the older backup that was offered.
    use_older: bool,
    /// The member went ahead without proof of the newest.
    confirm_unproven: bool,
    words: Vec<String>,
    payload: String,
    stage: RestoreStage,
    seed: String,
    as_own: bool,
    answer: RestoreAnswer,
    store: Option<Store>,
    own: Option<KeepOwn>,
    held_as: Option<String>,
    adoption: Adoption,
}

impl RestoreJob {
    fn step(&mut self, env: &Env, reply: Option<Reply>) -> Step<Out> {
        let mut reply = reply;
        loop {
            match self.stage {
                RestoreStage::Start => {
                    self.stage = RestoreStage::Loaded;
                    return Step::Ask(Ask::Secrets(VaultSecrets::load_ops()));
                }
                RestoreStage::Loaded => {
                    if !env.secrets.loaded() {
                        return done(Restored::Refused(Refusal::StoreUnavailable));
                    }
                    self.words = self.words.iter().map(|w| w.trim().to_lowercase()).collect();
                    let Some(seed) = door::seed(env.ctx, &self.words) else {
                        return done(Restored::Refused(Refusal::NotAPhrase));
                    };
                    // WORDS THAT ARE NOT THE MEMBER'S, on a phone whose vaults
                    // open with the member's, are a vault on its own words
                    // (R-1047-E18), or one the keychain already holds an entry
                    // for.
                    self.as_own = conflicts(env.secrets, &seed)
                        || env.secrets.own_seed_matching(&seed).is_some();
                    let Some(request) =
                        door::restore_request(&Source::Words(self.words.clone()), &self.payload)
                    else {
                        return done(Restored::Unreachable);
                    };
                    self.seed = seed;
                    let mut request = request;
                    request.use_older = self.use_older;
                    request.confirm_unproven = self.confirm_unproven;
                    request.consents = self.consents.clone();
                    request.replace_unsent = self.replace_unsent.clone();
                    request.replace_here.clone_from(&self.replace_here);
                    self.stage = RestoreStage::Asked;
                    return Step::Ask(Ask::Restore(request));
                }
                RestoreStage::Asked => {
                    let answer = match reply.take() {
                        Some(Reply::Restored(Ok(answer))) => answer,
                        Some(Reply::Restored(Err(why))) => return done(stopped(why)),
                        _ => return done(Restored::Unreachable),
                    };
                    if answer.vaults.is_empty()
                        && answer.offers.is_empty()
                        && answer.unproven.is_empty()
                        && let Some(here) = answer.here
                    {
                        return done(Restored::Here(here));
                    }
                    // AN OLDER BACKUP OFFERED claims and restores nothing: the member decides.
                    if answer.vaults.is_empty() && !answer.offers.is_empty() {
                        return done(Restored::Offer(answer.offers));
                    }
                    // A NEWEST IT CANNOT PROVE claims and restores nothing either.
                    if answer.vaults.is_empty() && !answer.unproven.is_empty() {
                        return done(Restored::Unproven(answer.unproven));
                    }
                    if answer.vaults.is_empty() && !answer.unsent.is_empty() {
                        return done(Restored::Unsent(answer.unsent));
                    }
                    if answer.vaults.is_empty()
                        && answer.unclaimed.iter().any(|vault| vault.claimed)
                    {
                        return done(Restored::Unfinished(answer.device));
                    }
                    if answer.vaults.is_empty()
                        && answer.unclaimed.iter().any(|vault| vault.newer_here)
                    {
                        return done(Restored::NewerHere);
                    }
                    if answer.vaults.is_empty() {
                        return done(Restored::NothingHeld);
                    }
                    self.answer = answer;
                    if self.as_own {
                        if let Some(id) = env.secrets.own_seed_matching(&self.seed) {
                            let mut ops = vec![VaultSecrets::mark_saved_for(Some(&id))];
                            if let Some(words) = clean_words(&self.words) {
                                ops.push(VaultSecrets::remember_own_words(&id, &words));
                            }
                            self.held_as = Some(id);
                            self.stage = RestoreStage::Marking;
                            return Step::Ask(Ask::Secrets(ops));
                        }
                        self.own =
                            Some(KeepOwn::new(self.words.clone(), String::new(), true, true));
                        self.stage = RestoreStage::KeepingOwn;
                    } else {
                        self.store = Some(Store::new(
                            self.seed.clone(),
                            self.words.clone(),
                            true,
                            true,
                        ));
                        self.stage = RestoreStage::Storing;
                    }
                }
                RestoreStage::Marking => match self.held_as.take() {
                    Some(id) => return self.adopted_as(env, &id),
                    None => return self.not_kept(env, Refusal::StoreRefused),
                },
                RestoreStage::KeepingOwn => {
                    let Some(own) = self.own.as_mut() else {
                        return self.not_kept(env, Refusal::StoreRefused);
                    };
                    match own.step(env, reply.take()) {
                        Step::Ask(ask) => return Step::Ask(ask),
                        Step::Done(Ok(id)) => return self.adopted_as(env, &id),
                        Step::Done(Err(why)) => return self.not_kept(env, why),
                    }
                }
                RestoreStage::Storing => {
                    let Some(store) = self.store.as_mut() else {
                        return self.not_kept(env, Refusal::StoreRefused);
                    };
                    match store.step(env, reply.take()) {
                        Step::Ask(ask) => return Step::Ask(ask),
                        Step::Done(Err(why)) => return self.not_kept(env, why),
                        Step::Done(Ok(())) => {
                            self.stage = RestoreStage::Adopted;
                        }
                    }
                }
                RestoreStage::Adopted => {
                    match self.adoption.step(env, &self.answer, reply.take()) {
                        Step::Ask(ask) => return Step::Ask(ask),
                        Step::Done(Err(why)) => return self.not_kept(env, why),
                        Step::Done(Ok(_)) if env.keeper.take_back() => {
                            return done(Restored::Unfinished(self.answer.device.clone()));
                        }
                        Step::Done(Ok(added)) => {
                            return done(Restored::Done {
                                answer: Box::new(self.answer.clone()),
                                added,
                                missing: Vec::new(),
                            });
                        }
                    }
                }
            }
        }
    }

    fn not_kept(&self, env: &Env, why: Refusal) -> Step<Out> {
        done(not_kept(env, &self.answer.device, why))
    }

    /// The vaults came back on entry `id`'s seed: tag and hold them.
    fn adopted_as(&mut self, env: &Env, id: &str) -> Step<Out> {
        self.answer = self.answer.tagged_own(id);
        self.stage = RestoreStage::Adopted;
        self.step(env, None)
    }
}

/// The claim landed and this phone could not keep what came back. A vault that was to take the
/// place of the one here is given up whole, so that one stays in front.
fn not_kept(env: &Env, device: &str, why: Refusal) -> Restored {
    if env.keeper.take_back() {
        Restored::Unfinished(device.to_owned())
    } else {
        Restored::Refused(why)
    }
}

fn done(restored: Restored) -> Step<Out> {
    Step::Done(Out::Restored(restored))
}

struct Target {
    seed: String,
    /// The entry and its label, for a vault on its own words.
    own: Option<(String, String)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HeldStage {
    Start,
    Loaded,
    Asked,
    Settled,
    Adopted,
    Installing,
}

struct Held {
    consents: Vec<wire::RestoreConsent>,
    replace_unsent: Vec<wire::UnsentConsent>,
    replace_here: String,
    use_older: bool,
    confirm_unproven: bool,
    /// An older backup offered, or a newest unproven: the member decides before anything lands.
    asking: Option<Restored>,
    payload: String,
    stage: HeldStage,
    targets: Vec<Target>,
    at: usize,
    answers: Vec<RestoreAnswer>,
    missing: Vec<String>,
    refusal: Option<Restored>,
    added: usize,
    adoption: Adoption,
}

impl Held {
    fn step(&mut self, env: &Env, reply: Option<Reply>) -> Step<Out> {
        let mut reply = reply;
        loop {
            match self.stage {
                HeldStage::Start => {
                    self.stage = HeldStage::Loaded;
                    return Step::Ask(Ask::Secrets(VaultSecrets::load_ops()));
                }
                HeldStage::Loaded => {
                    if !env.secrets.loaded() {
                        return done(Restored::Refused(Refusal::StoreUnavailable));
                    }
                    // EVERY SEED THE KEYCHAIN CARRIED (R-1047-E18): the member's,
                    // and each vault kept on its own words, asked in turn. One
                    // that answered with nothing, or was refused, does not stop
                    // the others.
                    if let Some(seed) = env.secrets.seed() {
                        self.targets.push(Target { seed, own: None });
                    }
                    for entry in env.secrets.own_seeds() {
                        self.targets.push(Target {
                            seed: entry.seed_hex.clone(),
                            own: Some((entry.id.clone(), entry.label.clone())),
                        });
                    }
                    if self.targets.is_empty() {
                        return done(Restored::Refused(Refusal::NotAPhrase));
                    }
                    self.stage = HeldStage::Adopted;
                }
                // Between targets: ask the next, or finish.
                HeldStage::Adopted => {
                    let Some(target) = self.targets.get(self.at) else {
                        if self.answers.is_empty()
                            && let Some(asking) = self.asking.take()
                        {
                            return done(asking);
                        }
                        if self.answers.is_empty() {
                            return self.finish();
                        }
                        self.stage = HeldStage::Installing;
                        continue;
                    };
                    let request =
                        door::restore_request(&Source::Seed(target.seed.clone()), &self.payload);
                    let Some(mut request) = request else {
                        self.refuse_target(Restored::Unreachable);
                        self.at += 1;
                        continue;
                    };
                    request.use_older = self.use_older;
                    request.confirm_unproven = self.confirm_unproven;
                    request.consents = self.consents.clone();
                    request.replace_unsent = self.replace_unsent.clone();
                    request.replace_here.clone_from(&self.replace_here);
                    self.stage = HeldStage::Asked;
                    return Step::Ask(Ask::Restore(request));
                }
                HeldStage::Asked => {
                    let result = match reply.take() {
                        Some(Reply::Restored(result)) => result,
                        _ => Err(RestoreRefusal::Unreachable),
                    };
                    match result {
                        Ok(answer) if !answer.vaults.is_empty() => {
                            let own = self.targets[self.at].own.clone();
                            match own {
                                None => {
                                    // The seed is SETTLED once the gateway brought
                                    // something back: the restore is what records
                                    // the indices the words spent.
                                    self.stage = HeldStage::Settled;
                                    self.answers.push(answer);
                                    return Step::Ask(Ask::Secrets(vec![
                                        VaultSecrets::settle_seed(),
                                    ]));
                                }
                                Some((id, _)) => {
                                    let tagged = answer.tagged_own(&id);
                                    self.answers.push(tagged);
                                    self.next_target(env);
                                    self.stage = HeldStage::Adopted;
                                    continue;
                                }
                            }
                        }
                        Ok(answer)
                            if !answer.offers.is_empty()
                                || !answer.unproven.is_empty()
                                || !answer.unsent.is_empty()
                                || answer.here.is_some() =>
                        {
                            if let Some((_, label)) = &self.targets[self.at].own {
                                self.missing.push(label.clone());
                            }
                            self.asking.get_or_insert(if !answer.unsent.is_empty() {
                                Restored::Unsent(answer.unsent)
                            } else if !answer.offers.is_empty() {
                                Restored::Offer(answer.offers)
                            } else if !answer.unproven.is_empty() {
                                Restored::Unproven(answer.unproven)
                            } else {
                                answer.here.map_or(Restored::NothingHeld, Restored::Here)
                            });
                        }
                        Ok(answer) if answer.unclaimed.iter().any(|vault| vault.claimed) => {
                            self.refuse_target(Restored::Unfinished(answer.device));
                        }
                        Ok(answer) if answer.unclaimed.iter().any(|vault| vault.newer_here) => {
                            self.refuse_target(Restored::NewerHere);
                        }
                        Ok(_) => {
                            if let Some((_, label)) = &self.targets[self.at].own {
                                self.missing.push(label.clone());
                            }
                        }
                        Err(why) => self.refuse_target(stopped(why)),
                    }
                    self.at += 1;
                    self.stage = HeldStage::Adopted;
                }
                HeldStage::Settled => {
                    if !secrets_of(reply.take())
                        .first()
                        .is_some_and(|answer| answer.ok)
                    {
                        self.answers.pop();
                        self.refuse_target(Restored::Refused(Refusal::StoreRefused));
                    }
                    self.next_target(env);
                    self.stage = HeldStage::Adopted;
                }
                HeldStage::Installing => {
                    let answer = RestoreAnswer::merged(self.answers.clone());
                    match self.adoption.step(env, &answer, reply.take()) {
                        Step::Ask(ask) => return Step::Ask(ask),
                        Step::Done(Err(why)) => {
                            return done(not_kept(env, &answer.device, why));
                        }
                        Step::Done(Ok(_)) if env.keeper.take_back() => {
                            return done(Restored::Unfinished(answer.device));
                        }
                        Step::Done(Ok(added)) => {
                            self.added = added;
                            return self.finish();
                        }
                    }
                }
            }
        }
    }

    /// ONE VAULT IS ON THE PHONE: with one here already, the first that came back takes its place
    /// and no other is asked for.
    fn next_target(&mut self, env: &Env) {
        self.at = if env.keeper.holds_a_vault() && !self.answers.is_empty() {
            self.targets.len()
        } else {
            self.at + 1
        };
    }

    fn refuse_target(&mut self, refusal: Restored) {
        if self.refusal.is_none() {
            self.refusal = Some(refusal);
        }
        if let Some((_, label)) = self.targets.get(self.at).and_then(|t| t.own.as_ref()) {
            self.missing.push(label.clone());
        }
    }

    fn finish(&mut self) -> Step<Out> {
        if self.answers.is_empty() {
            return done(self.refusal.take().unwrap_or(Restored::NothingHeld));
        }
        done(Restored::Done {
            answer: Box::new(RestoreAnswer::merged(std::mem::take(&mut self.answers))),
            added: self.added,
            missing: std::mem::take(&mut self.missing),
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RekeyStage {
    Start,
    Loaded,
    Storing,
}

struct RekeyJob {
    words: Vec<String>,
    stage: RekeyStage,
    store: Option<Store>,
}

impl RekeyJob {
    fn step(&mut self, env: &Env, reply: Option<Reply>) -> Step<Out> {
        let mut reply = reply;
        loop {
            match self.stage {
                RekeyStage::Start => {
                    self.stage = RekeyStage::Loaded;
                    return Step::Ask(Ask::Secrets(VaultSecrets::load_ops()));
                }
                RekeyStage::Loaded => {
                    if !env.secrets.loaded() {
                        return rekeyed(Rekeyed::Refused(Refusal::StoreUnavailable));
                    }
                    let words: Vec<String> =
                        self.words.iter().map(|w| w.trim().to_lowercase()).collect();
                    let Some(seed) = door::seed(env.ctx, &words) else {
                        return rekeyed(Rekeyed::Refused(Refusal::NotAPhrase));
                    };
                    if conflicts(env.secrets, &seed) {
                        return rekeyed(Rekeyed::Refused(Refusal::DifferentWords));
                    }
                    // NOTHING IS STORED FOR A PHONE WITH NO INDEX: an unkeyed
                    // vault with no recorded index was never sealed under any
                    // index this phone knows, and a guessed one could be the
                    // gateway's copy of another vault.
                    if env.keeper.indexed_holdings() == 0 {
                        return rekeyed(Rekeyed::NoneToKey);
                    }
                    self.store = Some(Store::new(seed, words, true, true));
                    self.stage = RekeyStage::Storing;
                }
                RekeyStage::Storing => {
                    let Some(store) = self.store.as_mut() else {
                        return rekeyed(Rekeyed::Refused(Refusal::StoreRefused));
                    };
                    match store.step(env, reply.take()) {
                        Step::Ask(ask) => return Step::Ask(ask),
                        Step::Done(Err(why)) => return rekeyed(Rekeyed::Refused(why)),
                        Step::Done(Ok(())) => {
                            return rekeyed(Rekeyed::Done(env.keeper.rekey()));
                        }
                    }
                }
            }
        }
    }
}

fn rekeyed(outcome: Rekeyed) -> Step<Out> {
    Step::Done(Out::Rekeyed(outcome))
}

// ---------------------------------------------------------------------------
// The runner
// ---------------------------------------------------------------------------

/// What a runner step did: the effects to send, and the job's answer once it
/// has one.
#[derive(Default)]
pub struct Progress {
    pub effects: Vec<wire::Effect>,
    pub out: Option<Out>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Awaiting {
    Nothing,
    Secrets,
    /// A restore is out on a worker thread.
    Restore,
}

/// Drives one [`Job`] at a time for a screen.
pub struct Runner {
    job: Option<Job>,
    restore_request: Option<wire::RestoreRequest>,
    grants: Option<secrets::GrantStorage>,
    sent: Vec<wire::SecretOp>,
    awaiting: Awaiting,
}

impl Default for Runner {
    fn default() -> Self {
        Self {
            job: None,
            restore_request: None,
            grants: None,
            sent: Vec::new(),
            awaiting: Awaiting::Nothing,
        }
    }
}

impl Runner {
    /// Whether a job is out.
    #[must_use]
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// Start `job`. A job already running is replaced: its answer is no longer
    /// wanted.
    pub fn begin(&mut self, job: Job, env: &Env) -> Progress {
        self.job = Some(job);
        self.restore_request = None;
        self.grants = None;
        self.awaiting = Awaiting::Nothing;
        self.sent.clear();
        self.drive(env, None)
    }

    /// Take the shell's answer to the effect the job is waiting on. `None` when
    /// `result` answers something else.
    pub fn answered(&mut self, result: &wire::EffectResult, env: &Env) -> Option<Progress> {
        use wire::effect_result::Outcome;
        if let Some(grants) = &mut self.grants {
            let answers = match result.outcome.as_ref() {
                Some(Outcome::Secrets(batch)) => &batch.answers[..],
                Some(Outcome::Failed(_)) => &[],
                _ => return None,
            };
            match grants.answered(env.secrets, answers) {
                secrets::GrantStep::Store(ops) => {
                    return Some(Progress {
                        effects: vec![secrets::effect(ops)],
                        out: None,
                    });
                }
                secrets::GrantStep::Ready(tokens) => {
                    let request = self.restore_request.as_mut()?;
                    request
                        .credentials
                        .get_or_insert_default()
                        .saved
                        .extend(tokens);
                    door::send_restore(env.ctx, request.clone());
                    self.awaiting = Awaiting::Restore;
                    self.grants = None;
                    return Some(Progress::default());
                }
                secrets::GrantStep::Failed => {
                    self.grants = None;
                    self.restore_request = None;
                    self.job = None;
                    self.awaiting = Awaiting::Nothing;
                    return Some(Progress {
                        effects: Vec::new(),
                        out: Some(Out::Restored(Restored::Refused(Refusal::StoreRefused))),
                    });
                }
            }
        }
        let reply = match (self.awaiting, result.outcome.as_ref()) {
            (Awaiting::Secrets, Some(Outcome::Secrets(batch))) => {
                env.secrets.absorb(&self.sent, &batch.answers);
                Reply::Secrets(batch.answers.clone())
            }
            // A shell that failed the batch answers nothing: the job reads the
            // cache as it was and refuses what it cannot confirm.
            (Awaiting::Secrets, Some(Outcome::Failed(_))) => {
                env.secrets.absorb(&self.sent, &[]);
                Reply::Secrets(Vec::new())
            }
            _ => return None,
        };
        self.awaiting = Awaiting::Nothing;
        Some(self.drive(env, Some(reply)))
    }

    /// Take a restore's answer from the worker thread. `None` when no restore is
    /// out.
    pub fn off_thread(&mut self, done: &wire::OffThreadDone, env: &Env) -> Option<Progress> {
        if self.awaiting != Awaiting::Restore || done.tag != door::RESTORE {
            return None;
        }
        self.awaiting = Awaiting::Nothing;
        let answer = door::restored(done);
        if let Ok(answer) = &answer
            && !answer.credentials_to_store.is_empty()
        {
            let grants = secrets::GrantStorage::new(answer.credentials_to_store.clone());
            let effect = grants.effect();
            self.grants = Some(grants);
            return Some(Progress {
                effects: vec![effect],
                out: None,
            });
        }
        self.restore_request = None;
        Some(self.drive(env, Some(Reply::Restored(answer))))
    }

    fn drive(&mut self, env: &Env, reply: Option<Reply>) -> Progress {
        let mut reply = reply;
        let mut progress = Progress::default();
        loop {
            let Some(job) = self.job.as_mut() else {
                return progress;
            };
            match job.step(env, reply.take()) {
                Step::Done(out) => {
                    self.job = None;
                    progress.out = Some(out);
                    return progress;
                }
                Step::Ask(Ask::Secrets(ops)) => {
                    if ops.is_empty() {
                        reply = Some(Reply::Secrets(Vec::new()));
                        continue;
                    }
                    progress.effects.push(secrets::effect(ops.clone()));
                    self.sent = ops;
                    self.awaiting = Awaiting::Secrets;
                    return progress;
                }
                Step::Ask(Ask::Restore(mut request)) => {
                    request.credentials = Some(wire::WriterCredentials::default());
                    self.restore_request = Some(request.clone());
                    door::send_restore(env.ctx, request);
                    self.awaiting = Awaiting::Restore;
                    return progress;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "enrollment/adoption_tests.rs"]
mod adoption_tests;
