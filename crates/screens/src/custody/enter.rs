//! TYPE THE 24 WORDS BACK (`words.enter`; #1047 E1, R-1047-E3/E5).
//!
//! One grid, three purposes:
//!
//! * **Restore**: a fresh install, or a phone told to restore first. The words
//!   bring every vault back from the gateway whose pairing code is typed (or
//!   scanned) beside them. The control waits for both (#1080 A23), except when
//!   this phone holds the vault already: its gateway needs no code (#1301).
//! * **Rekey**: Locker's "needs your 24 words" wall, or pairing's NEEDS_WORDS.
//!   The words go back to this phone's own vaults, which reopen keyed. The
//!   origin names which door, and the body explains the words in that door's
//!   terms (#1047 F5). When no vault here has an index to key, the screen
//!   offers the restore instead, keeping what was typed and drawing the pairing
//!   code's field.
//! * **Restore from the held seed**: the phone already holds a seed the
//!   synchronised keychain carried here: no grid, only the gateway's pairing
//!   code, and the restore runs from that seed once it is pasted (Q-1047-18).
//!   `words_label` leaves it for the grid, for a member whose keychain key is
//!   not the one their backup was sealed with. **A restore opened while a seed
//!   is held restores from it**: asking for 24 words the member need not have
//!   kept would hide the restore that needs none.
//!
//! Every cell is judged by the CORE as it is typed (`PhraseRequest.check`, a
//! fast door): a list word or not, suggestions for a prefix, and the phrase's
//! verdict, in order: count, an unknown word, the checksum. The primary control
//! opens only on a VALID verdict for exactly what is on screen: the verdict is
//! computed with each edit, so it can never be for other words. The words are
//! dropped the moment a restore or a re-key succeeds, and on leaving.
//!

use std::fmt;

use centraid_api_proto::core_v1 as wire;
use wire::screen_event::Kind as E;
use wire::words_enter_state::Phase;
use wire::{WordsEnterOrigin as Origin, WordsEnterPurpose as Purpose};

use centraid_gateway::rules::payload::PairPayload;

use super::door::{self, Here, Judged, Source, Verdict};
use super::enrollment::{Env, Job, Out, Progress, Refusal, Rekeyed, Restored, Runner};
use super::keeper::{Absent, Keeper, KeeperSlot};
use super::secrets::{VaultSecrets, WORDS};
use crate::backup::{claim, states};
use crate::kit::owner::{Answer, Leaving, NoPasscode, OwnerGate};
use crate::pairing::laptop::{code_of, code_shown, is_text, ticket_of};
use crate::room::blocks::{ROOM_A, ROOM_B, ROOM_C, ROOM_D, RoomProgress, courtyard, room_bar};
use crate::screen::{Ctx, Screen};
use crate::strings::{Locale, custody as words, fill};

#[must_use]
pub fn build(
    secrets: &VaultSecrets,
    keeper: &KeeperSlot,
    route: &wire::Route,
) -> Option<Box<dyn Screen>> {
    let (purpose, origin) = match &route.args {
        Some(wire::route::Args::WordsEnter(args)) => (
            Purpose::try_from(args.purpose).unwrap_or(Purpose::Unspecified),
            Origin::try_from(args.origin).unwrap_or(Origin::Unspecified),
        ),
        _ => (Purpose::Unspecified, Origin::Unspecified),
    };
    Some(Box::new(Enter::new(
        secrets.clone(),
        keeper.clone(),
        purpose,
        origin,
    )))
}

/// What the pairing code calls its backup device: the gateway's own name, else the host of the
/// first address it dials, as the core names a destination. `None` for text that is no code.
fn device_of(endpoint: &str) -> Option<String> {
    let payload = PairPayload::parse(endpoint).ok()?;
    let named = payload
        .label
        .as_deref()
        .map(str::trim)
        .filter(|label| !label.is_empty())
        .map(str::to_owned);
    named.or_else(|| {
        let first = payload.addrs.first()?;
        let host = first
            .rsplit_once(':')
            .map_or(first.as_str(), |(host, _)| host);
        Some(
            host.trim_start_matches('[')
                .trim_end_matches(']')
                .to_owned(),
        )
    })
}

/// A sentence the screen says about what just happened, kept as the fact so it
/// is worded in the viewer's locale when drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Notice {
    /// The phrase's own verdict, when the words on screen have one worth saying.
    None,
    Unreachable,
    WrongCode,
    CodeNotFound,
    NothingHeld,
    NewerHere,
    NotTaken,
    DidNotCheck,
    Refusal(Refusal),
    RekeyNone,
    PhotoUnread,
    /// The owner check's own sentence (`Enter::owner_line`).
    Owner,
}

/// The kinds that say what a vault holds. A Locker item is not one, and neither is what every new
/// vault starts with.
const SAID_KINDS: [&str; 10] = [
    "photo", "note", "document", "person", "event", "task", "txn", "workout", "reading", "touch",
];
const SAID_AT_MOST: usize = 3;

/// Why a restore stopped with nothing to take (`Phase::Stopped`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stopped {
    /// No backup the device holds opens in this version.
    None,
    /// A newer Centraid made the backup.
    Newer,
    /// A claim landed and the vault could not be kept here: restore again.
    Unfinished,
    /// The backup is of another vault, and the one here may not go yet (`Enter::vault_here`).
    First,
}

/// Which backup the member said yes to, and the consents that name it.
#[derive(Clone)]
enum Agreed {
    Older(Vec<wire::RestoreConsent>),
    Unproven(Vec<wire::RestoreConsent>),
}

/// `words.enter`'s machine. **Redacted**: `cells` are the member's words.
pub struct Enter {
    secrets: VaultSecrets,
    keeper: KeeperSlot,
    runner: Runner,
    phase: Phase,
    purpose: Purpose,
    origin: Origin,
    /// The locale of the last event, for sentences made when an answer lands.
    locale: Locale,
    started: bool,
    finished: bool,
    /// The seed question is still being read: nothing is drawn yet.
    loading: bool,
    cells: Vec<String>,
    /// The word last typed in, by its place in `cells`: it is not judged while it may still grow.
    typing_at: Option<usize>,
    /// The code as its boxes hold it, or the pairing text a QR code carried.
    endpoint: String,
    /// What this phone already has for the key in hand.
    here: Here,
    /// The member asked to type a code although this phone knows the device.
    code_wanted: bool,
    /// The backup device by the name the last answer gave it; the pairing code names it when
    /// it holds the name itself.
    device: Option<String>,
    /// Whether the shell can scan with a camera.
    camera: bool,
    verdict: Option<Verdict>,
    notice: Notice,
    /// Why the restore stopped, while `Phase::Stopped` is drawn.
    stopped: Option<Stopped>,
    /// A re-key found nothing to key; the primary control restores instead.
    offer_restore: bool,
    /// The older backups offered in place of a newest that would not open, while the member
    /// decides (`Phase::Offer`); empty otherwise.
    offers: Vec<door::OfferAt>,
    /// The newest backup found when it cannot be proven the newest, while the member decides
    /// (drawn as `Phase::Offer`, the same ask-and-answer); empty otherwise.
    unproven: Vec<door::UnprovenAt>,
    /// The vaults whose copy here holds changes no backup has, while the member decides
    /// (drawn as `Phase::Offer`, with "Replace anyway"); empty otherwise (#1301).
    unsent: Vec<door::UnsentAt>,
    /// The vault here, when the backup is of another one: asked about (drawn as `Phase::Offer`), or
    /// the reason the restore stopped (#1301).
    vault_here: Option<Box<wire::VaultHere>>,
    /// The vault here the member agreed to have removed, for this restore only.
    replacing: Option<String>,
    /// When the older backup the member said yes to was taken, to date the question after it.
    older_ms: Option<i64>,
    /// The yes this restore already has to an older or unproven backup. Replace anyway goes ahead
    /// with it: without it the core asks that question again, and the two stops never end.
    agreed: Option<Agreed>,
    /// The member's zone and clock, as the last event said, for dating the offer.
    zone: String,
    cycle: crate::kit::civil::HourCycle,
    /// A held-seed restore: the name of each vault on its own words it will
    /// also ask for (R-1047-E18).
    held_keys: Vec<String>,
    /// The owner check a restore asks first; a brand-new phone may have no
    /// passcode, so it warns and goes ahead.
    gate: OwnerGate,
    /// What the check was raised for.
    going: Option<Go>,
    /// The sentence the check left for the notice line.
    owner_line: String,
    /// Bytes of the records back so far and in all, from the core while the restore runs.
    records: Option<(u64, u64)>,
}

/// The restore that waits on the owner check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Go {
    /// A re-key found nothing to key: restore with the typed words.
    Offered,
    /// A held-seed restore.
    Held,
    /// The words on screen, restored.
    Typed,
}

impl fmt::Debug for Enter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Enter(phase={:?}, purpose={:?}, <redacted>)",
            self.phase, self.purpose
        )
    }
}

fn blank_cells() -> Vec<String> {
    vec![String::new(); WORDS]
}

impl Enter {
    fn new(secrets: VaultSecrets, keeper: KeeperSlot, purpose: Purpose, origin: Origin) -> Self {
        Self {
            secrets,
            keeper,
            runner: Runner::default(),
            phase: Phase::Entering,
            purpose: if purpose == Purpose::Unspecified {
                Purpose::Restore
            } else {
                purpose
            },
            origin,
            locale: Locale::En,
            started: false,
            finished: false,
            loading: false,
            cells: blank_cells(),
            typing_at: None,
            endpoint: String::new(),
            here: Here::default(),
            code_wanted: false,
            device: None,
            camera: false,
            verdict: None,
            notice: Notice::None,
            stopped: None,
            offer_restore: false,
            offers: Vec::new(),
            unproven: Vec::new(),
            unsent: Vec::new(),
            vault_here: None,
            replacing: None,
            older_ms: None,
            agreed: None,
            zone: String::new(),
            cycle: crate::kit::civil::HourCycle::default(),
            held_keys: Vec::new(),
            gate: OwnerGate::default(),
            going: None,
            owner_line: String::new(),
            records: None,
        }
    }

    /// Whether any word is held. For the tests; never the words.
    #[must_use]
    pub fn holds_words(&self) -> bool {
        self.cells.iter().any(|cell| !cell.is_empty())
    }

    /// Whether the primary control restores: every purpose but a re-key, and a
    /// re-key that found nothing to key and offers the restore instead. Such a
    /// control needs the gateway's pairing code (#1080 A23).
    fn restores(&self) -> bool {
        self.purpose != Purpose::Rekey || self.offer_restore
    }

    /// The device a restore can reach with the key alone, unless the member wants a code.
    fn known(&self) -> Option<&str> {
        self.here.device.as_deref().filter(|_| !self.code_wanted)
    }

    fn scanned(&self) -> bool {
        is_text(&self.endpoint)
    }

    /// Whether there is a device to ask: one this phone knows, a scanned code or all 8 characters.
    fn device_ready(&self) -> bool {
        self.known().is_some() || self.scanned() || code_of(&self.endpoint).is_some()
    }

    /// The core called exactly these words a phrase.
    fn valid(&self) -> bool {
        self.verdict
            .as_ref()
            .is_some_and(|verdict| verdict.verdict == Judged::Valid)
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

    fn off_thread(&mut self, done: &wire::OffThreadDone, ctx: &Ctx) -> Vec<wire::Effect> {
        let keeper = self.keeper.get();
        let absent = Absent;
        let keeper: &dyn Keeper = keeper.as_deref().unwrap_or(&absent);
        let env = Env {
            ctx,
            secrets: &self.secrets,
            keeper,
        };
        match self.runner.off_thread(done, &env) {
            Some(progress) => self.progressed(progress, ctx),
            None => Vec::new(),
        }
    }

    fn progressed(&mut self, progress: Progress, ctx: &Ctx) -> Vec<wire::Effect> {
        if let Some(out) = progress.out {
            // A late answer to a screen that was left changes nothing.
            if !self.finished {
                self.job_done(out, ctx);
            }
        }
        progress.effects
    }

    fn job_done(&mut self, out: Out, ctx: &Ctx) {
        match out {
            Out::Done => self.opened(ctx),
            Out::Restored(outcome) => self.restored(outcome),
            Out::Rekeyed(outcome) => self.rekeyed(outcome),
            _ => {}
        }
    }

    /// A RESTORE OPENED WHILE A SEED IS HELD RESTORES FROM IT. iCloud Keychain,
    /// or Block Store inside Android's setup wizard, may have put the key on
    /// this phone before the app first ran. A vault on its own words the
    /// keychain carried counts as held too (R-1047-E18). The key of a vault that never had a backup
    /// device opens none, so there the member types the key of the backup they want.
    fn opened(&mut self, ctx: &Ctx) {
        if !self.loading {
            return;
        }
        self.loading = false;
        if !self.secrets.loaded() {
            self.notice = Notice::Refusal(Refusal::StoreUnavailable);
            return;
        }
        let owned = self.secrets.own_seeds();
        let shared = self.secrets.seed();
        let only = owned.len() + usize::from(shared.is_some()) == 1;
        if let Some(seed) = shared.or_else(|| owned.first().map(|entry| entry.seed_hex.clone())) {
            let here = door::here(ctx, &Source::Seed(seed));
            if !(only && here.never_paired) {
                self.purpose = Purpose::RestoreHeld;
                self.here = here;
            }
        }
        if self.purpose == Purpose::RestoreHeld {
            self.held_keys = owned.into_iter().map(|entry| entry.label).collect();
        }
    }

    /// A CELL TYPED, AND THE WORDS THAT RAN ON. Typing "abandon ability" into
    /// cell 3 fills 3 and 4: the space is how a member moves to the next word,
    /// and a grid that swallowed it would make them tap 24 boxes. Nothing here
    /// reads the clipboard; this is what the keyboard sent.
    fn spread(&mut self, position: u32, text: &str) {
        let at = position as usize;
        if !(1..=WORDS).contains(&at) {
            return;
        }
        let parts: Vec<&str> = text.split([' ', '\n', '\t']).collect();
        self.typing_at = Some(at - 1);
        if parts.len() <= 1 {
            self.cells[at - 1] = text.to_owned();
            return;
        }
        let mut at = at - 1;
        for (index, part) in parts.iter().enumerate() {
            if at >= WORDS {
                return;
            }
            if part.is_empty() && index > 0 {
                continue;
            }
            self.cells[at] = (*part).to_owned();
            self.typing_at = Some(at);
            at += 1;
        }
    }

    fn edited(&mut self, ctx: &Ctx) {
        self.notice = Notice::None;
        self.offer_restore = false;
        self.verdict = door::check(ctx, &self.cells);
        self.here = if self.valid() {
            door::here(ctx, &Source::Words(self.cells.clone()))
        } else {
            Here::default()
        };
    }

    fn typed_code(&mut self, text: &str) {
        self.notice = Notice::None;
        self.device = None;
        self.endpoint = if is_text(text) {
            ticket_of(text)
        } else {
            code_shown(text)
        };
    }

    /// The payload a restore asks with: none when this phone knows the device.
    fn payload(&self) -> &str {
        if self.known().is_some() {
            ""
        } else {
            &self.endpoint
        }
    }

    /// The first word that is not on the list, once it cannot still be growing.
    fn wrong(&self) -> Option<usize> {
        let verdict = self.verdict.as_ref()?;
        let full = verdict.verdict != Judged::Incomplete;
        self.cells
            .iter()
            .zip(&verdict.cells)
            .enumerate()
            .find(|(at, (typed, cell))| {
                !typed.trim().is_empty()
                    && !cell.known
                    && (cell.suggestions.is_empty() || full && self.typing_at != Some(*at))
            })
            .map(|(at, _)| at)
    }

    fn entering(&self) -> bool {
        self.phase == Phase::Entering && !self.loading
    }

    /// The restore that answers the stop shown: yes to its older or unproven backup, to removing the
    /// vault here, or Replace anyway on top of those.
    fn go_ahead(&mut self) -> Job {
        if let Some(here) = self.vault_here.take() {
            self.replacing = Some(here.vault_id);
        }
        // REPLACE ANYWAY is the permission for what the stop showed, for this one job. The
        // list is taken, so nothing here can offer it to a second attempt.
        let replacing = !self.unsent.is_empty();
        let permission: Vec<_> = std::mem::take(&mut self.unsent)
            .into_iter()
            .filter_map(|local| local.consent)
            .collect();
        if !replacing && !self.unproven.is_empty() {
            let newest = self.unproven.iter();
            self.agreed = Some(Agreed::Unproven(
                newest.filter_map(|offer| offer.consent.clone()).collect(),
            ));
        } else if !replacing && !self.offers.is_empty() {
            self.older_ms = self.offers.first().map(|offer| offer.offered_taken_at_ms);
            let offers = self.offers.iter();
            self.agreed = Some(Agreed::Older(
                offers.filter_map(|offer| offer.consent.clone()).collect(),
            ));
        }
        let typed = self.cells.clone();
        self.work();
        let held = self.purpose == Purpose::RestoreHeld;
        let job = match (held, self.agreed.clone()) {
            (true, None) => Job::held(self.payload()),
            (false, None) => Job::restore(typed, self.payload()),
            (true, Some(Agreed::Older(yes))) => Job::held_older(self.payload()).with_consents(yes),
            (false, Some(Agreed::Older(yes))) => {
                Job::restore_older(typed, self.payload()).with_consents(yes)
            }
            (true, Some(Agreed::Unproven(yes))) => {
                Job::held_unproven(self.payload()).with_consents(yes)
            }
            (false, Some(Agreed::Unproven(yes))) => {
                Job::restore_unproven(typed, self.payload()).with_consents(yes)
            }
        };
        job.with_unsent_permission(permission)
            .replacing(self.replacing.as_deref().unwrap_or_default())
    }

    /// Where the way on from a stop is: back up, set a backup up, or save the key. The restore is
    /// started again afterwards, from nothing.
    fn go_first(&mut self, ctx: &Ctx) -> Vec<wire::Effect> {
        use wire::vault_here::Stop;
        let Some(here) = self.vault_here.take() else {
            return Vec::new();
        };
        let route = match here.stop() {
            Stop::NoBackup => crate::backup::routes::add_destination(false),
            Stop::KeyNotSaved => super::routes::show(),
            Stop::Unsent | Stop::Unspecified => {
                if !here.left_out && !here.read_only {
                    self.secrets
                        .conductor()
                        .ask(ctx, wire::pass_asked::Ask::BackUpNow);
                }
                crate::backup::routes::home()
            }
        };
        self.close();
        vec![wire::Effect {
            kind: Some(wire::effect::Kind::OpenRoute(wire::OpenRoute {
                route: Some(route),
            })),
        }]
    }

    fn primary(&mut self, ctx: &Ctx) -> Vec<wire::Effect> {
        if self.phase == Phase::Done {
            self.close();
            return Vec::new();
        }
        // YES TO WHAT THE STOP SHOWED: the owner check was passed for this restore already.
        if self.phase == Phase::Offer {
            let job = self.go_ahead();
            return self.begin(job, ctx);
        }
        if self.phase == Phase::Stopped && self.stopped == Some(Stopped::First) {
            return self.go_first(ctx);
        }
        if !self.entering() {
            return Vec::new();
        }
        self.agreed = None;
        self.replacing = None;
        self.older_ms = None;
        // A RESTORE NAMES ITS GATEWAY (#1080 A23): the core refuses one with no
        // pairing code, and that refusal would read as "could not reach your
        // backup device". The control is disabled; a stray tap does nothing.
        if self.restores() && !self.device_ready() {
            return Vec::new();
        }
        if self.gate.asking() {
            return Vec::new();
        }
        let go = if self.offer_restore {
            Go::Offered
        } else if self.purpose == Purpose::RestoreHeld {
            Go::Held
        } else if !self.valid() {
            return Vec::new();
        } else if self.purpose == Purpose::Rekey {
            // A re-key restores nothing: no owner check.
            self.work();
            return self.begin(Job::rekey(self.cells.clone()), ctx);
        } else {
            Go::Typed
        };
        // A RESTORE ASKS THE OWNER CHECK BEFORE IT STARTS (not on open).
        self.going = Some(go);
        self.notice = Notice::None;
        self.gate.begin(ctx.locale(), Leaving::Restore)
    }

    /// The restore the check was raised for, now that the phone said so.
    fn start(&mut self, go: Go, ctx: &Ctx) -> Vec<wire::Effect> {
        let typed = self.cells.clone();
        match go {
            Go::Offered => {
                self.purpose = Purpose::Restore;
                self.work();
                self.begin(Job::restore(typed, self.payload()), ctx)
            }
            Go::Held => {
                self.work();
                self.begin(Job::held(self.payload()), ctx)
            }
            Go::Typed => {
                self.work();
                self.begin(Job::restore(typed, self.payload()), ctx)
            }
        }
    }

    /// The owner check's answer.
    fn checked(&mut self, checked: &wire::OwnerChecked, ctx: &Ctx) -> Vec<wire::Effect> {
        let Some(go) = self.going.take() else {
            return Vec::new();
        };
        match self.gate.answer(ctx.locale(), NoPasscode::Warn, checked) {
            Some(Answer::Passed) => self.start(go, ctx),
            Some(Answer::PassedUnprotected(warning)) => {
                let effects = self.start(go, ctx);
                self.owner_line = warning;
                self.notice = Notice::Owner;
                effects
            }
            Some(Answer::Refused(sentence)) => {
                self.owner_line = sentence;
                self.notice = Notice::Owner;
                Vec::new()
            }
            Some(Answer::Cancelled) | None => Vec::new(),
        }
    }

    fn work(&mut self) {
        self.phase = Phase::Working;
        self.records = None;
        self.offer_restore = false;
        self.notice = Notice::None;
    }

    /// Leave, and drop every word.
    fn close(&mut self) {
        self.cells = blank_cells();
        self.verdict = None;
        self.finished = true;
    }

    /// A RESTORE'S ANSWER. Success leaves nothing to say here: the core brings
    /// the restored vault to the front and closes every screen, so the words go
    /// and the screen finishes. A refusal goes back to the grid with its reason.
    fn restored(&mut self, outcome: Restored) {
        if self.phase != Phase::Working {
            return;
        }
        match outcome {
            Restored::Done { .. } => {
                self.fresh(Phase::Entering, Purpose::Restore, Origin::Unspecified);
                self.close();
            }
            Restored::Offer(offers) => {
                self.device = offers.first().map(|offer| offer.device.clone());
                self.offers = offers;
                self.unproven.clear();
                self.unsent.clear();
                self.vault_here = None;
                self.phase = Phase::Offer;
                self.notice = Notice::None;
            }
            Restored::Unproven(newest) => {
                self.device = newest.first().map(|offer| offer.label.clone());
                let here = newest.first().and_then(|offer| offer.here.clone());
                self.unproven = newest;
                self.offers.clear();
                self.unsent.clear();
                self.vault_here = None;
                self.phase = Phase::Offer;
                self.notice = Notice::None;
                if let Some(here) = here {
                    self.met(here);
                }
            }
            Restored::Here(here) => {
                self.offers.clear();
                self.unproven.clear();
                self.unsent.clear();
                self.phase = Phase::Offer;
                self.notice = Notice::None;
                self.met(here);
            }
            Restored::Unsent(local) => {
                self.device = local.first().map(|ask| ask.device.clone());
                self.unsent = local;
                self.offers.clear();
                self.unproven.clear();
                self.vault_here = None;
                self.phase = Phase::Offer;
                self.notice = Notice::None;
            }
            Restored::Unreachable => self.back(Notice::Unreachable),
            Restored::WrongCode => {
                self.back(Notice::WrongCode);
                if self.scanned() {
                    self.endpoint.clear();
                }
            }
            Restored::CodeNotFound => self.back(Notice::CodeNotFound),
            Restored::NewerHere => self.back(Notice::NewerHere),
            Restored::NothingHeld => self.back(Notice::NothingHeld),
            Restored::NotTaken => self.back(Notice::NotTaken),
            Restored::Unfinished(device) => {
                self.device = Some(device);
                self.stop(Stopped::Unfinished);
            }
            Restored::DidNotCheck => self.back(Notice::DidNotCheck),
            Restored::CantOpen => self.stop(Stopped::None),
            Restored::NewerBuild => self.stop(Stopped::Newer),
            Restored::Refused(why) => self.back(Notice::Refusal(why)),
        }
    }

    /// The backup is of another vault than the one here. A stop has no way on from this page, so
    /// what was typed goes with it.
    fn met(&mut self, here: Box<wire::VaultHere>) {
        if here.stop() != wire::vault_here::Stop::Unspecified {
            self.unproven.clear();
            self.cells = blank_cells();
            self.verdict = None;
            self.replacing = None;
            self.stop(Stopped::First);
        }
        self.vault_here = Some(here);
    }

    fn rekeyed(&mut self, outcome: Rekeyed) {
        if self.phase != Phase::Working {
            return;
        }
        match outcome {
            Rekeyed::Done(_) => {
                let origin = self.origin;
                self.fresh(Phase::Done, Purpose::Rekey, origin);
            }
            // THE WORDS ARE KEPT ON SCREEN and the restore is offered: the
            // member typed 24 good words, and making them type them again to
            // reach the gateway would be a wall of our own making.
            Rekeyed::NoneToKey => {
                self.phase = Phase::Entering;
                self.notice = Notice::RekeyNone;
                self.offer_restore = true;
            }
            Rekeyed::Refused(why) => self.back(Notice::Refusal(why)),
        }
    }

    fn back(&mut self, notice: Notice) {
        self.phase = Phase::Entering;
        self.notice = notice;
        self.stopped = None;
    }

    /// The restore stopped with nothing to take: a screen of its own, the words kept for another
    /// backup device.
    fn stop(&mut self, why: Stopped) {
        self.phase = Phase::Stopped;
        self.notice = Notice::None;
        self.stopped = Some(why);
    }

    /// Start the model over in `phase`: no words, no verdict, no lists.
    fn fresh(&mut self, phase: Phase, purpose: Purpose, origin: Origin) {
        self.phase = phase;
        self.purpose = purpose;
        self.origin = origin;
        self.cells = blank_cells();
        self.typing_at = None;
        self.endpoint.clear();
        self.here = Here::default();
        self.code_wanted = false;
        self.device = None;
        self.camera = false;
        self.verdict = None;
        self.notice = Notice::None;
        self.offer_restore = false;
        self.held_keys.clear();
    }

    fn event(&mut self, event: wire::WordsEnterEvent, ctx: &Ctx) -> Vec<wire::Effect> {
        use wire::words_enter_event::Kind as K;
        let entering = self.entering();
        // A HELD-SEED RESTORE HAS NO GRID: a typed word has nowhere to land.
        let typing = entering && self.purpose != Purpose::RestoreHeld;
        match event.kind {
            Some(K::Typed(typed)) if typing => {
                let at = typed.position as usize;
                // A WORD SENT AGAIN UNCHANGED is one the member has left: it is judged as it stands.
                if at > 0 && self.cells.get(at - 1) == Some(&typed.text) {
                    self.typing_at = self.typing_at.filter(|typing| *typing != at - 1);
                    return Vec::new();
                }
                self.spread(typed.position, &typed.text);
                self.edited(ctx);
                Vec::new()
            }
            Some(K::Picked(picked)) if typing => {
                let at = picked.position as usize;
                if (1..=WORDS).contains(&at) {
                    self.cells[at - 1] = picked.word;
                    self.typing_at = Some(at - 1);
                    self.edited(ctx);
                }
                Vec::new()
            }
            Some(K::Endpoint(endpoint)) if entering => {
                self.typed_code(&endpoint.text);
                Vec::new()
            }
            // A SCAN STANDS IN FOR THE CODE; the restore still waits for the primary, because the
            // words may not be in yet.
            Some(K::Scanned(scanned)) if entering && self.restores() => {
                self.typed_code(&scanned.payload);
                Vec::new()
            }
            // A PHOTO WITH NO SQUARE keeps what was typed and says what to do.
            Some(K::Unread(_)) if entering && self.restores() => {
                self.notice = Notice::PhotoUnread;
                Vec::new()
            }
            Some(K::Capability(capability)) => {
                self.camera = capability.camera;
                Vec::new()
            }
            Some(K::Primary(_)) => self.primary(ctx),
            // A DIFFERENT BACKUP DEVICE: back to the scan step, the code field empty.
            Some(K::Another(_))
                if self.phase == Phase::Offer
                    || (self.phase == Phase::Stopped
                        && !matches!(self.stopped, Some(Stopped::Newer | Stopped::First))) =>
            {
                self.offers.clear();
                self.unproven.clear();
                self.unsent.clear();
                self.vault_here = None;
                self.endpoint.clear();
                self.device = None;
                self.code_wanted = true;
                self.back(Notice::None);
                Vec::new()
            }
            Some(K::Another(_)) if entering && self.known().is_some() => {
                self.code_wanted = true;
                self.notice = Notice::None;
                Vec::new()
            }
            Some(K::RestoreBytes(bytes)) if self.phase == Phase::Working => {
                self.records = Some((bytes.done, bytes.total));
                Vec::new()
            }
            Some(K::Secondary(_) | K::Dismissed(_)) => {
                self.close();
                Vec::new()
            }
            // THE KEYCHAIN'S KEY IS NOT THE BACKUP'S: draw the grid, keep the code.
            Some(K::UseWords(_)) if entering && self.purpose == Purpose::RestoreHeld => {
                self.purpose = Purpose::Restore;
                self.notice = Notice::None;
                self.here = Here::default();
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    /// The verdict sentence, when the words on screen have one worth saying.
    fn verdict_notice(&self) -> String {
        let locale = self.locale;
        let Some(verdict) = &self.verdict else {
            return String::new();
        };
        let filled = self
            .cells
            .iter()
            .filter(|cell| !cell.trim().is_empty())
            .count();
        if let Some(at) = self.wrong() {
            return fill(
                &words::unknown_word(locale),
                &[("n", &(at + 1).to_string())],
            );
        }
        match verdict.verdict {
            Judged::Valid | Judged::UnknownWord => String::new(),
            Judged::Incomplete => match filled {
                0 => String::new(),
                1 => words::count_one(locale),
                n => fill(&words::count_many(locale), &[("n", &n.to_string())]),
            },
            Judged::BadChecksum => words::bad_checksum(locale),
            Judged::TooMany => words::count_too_many(locale),
        }
    }

    /// When an offer's backup was taken, in the member's zone and clock.
    fn when(&self, ms: i64) -> String {
        let Ok(zone) = centraid_vault::time::FireZone::named(&self.zone) else {
            return String::new();
        };
        let at = zone.zoned_parts(ms);
        let local = format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}",
            at.year, at.month, at.day, at.hour, at.minute
        );
        let day = local
            .get(..10)
            .map(|day| crate::kit::civil::short(self.locale, day, ""));
        [
            day.unwrap_or_default(),
            crate::kit::civil::clock_for(self.locale, &local, self.cycle),
        ]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
    }

    /// The backup a restore found, before it takes anything: whose it is, what it replaces and
    /// whether a newer one may exist (the first, when several vaults are asked at once).
    fn unproven_body(&self) -> String {
        let Some(newest) = self.unproven.first() else {
            return String::new();
        };
        states::restore_ask(
            self.locale,
            &newest.label,
            newest.replaces,
            &self.elsewhere(newest),
        )
    }

    fn elsewhere(&self, newest: &door::UnprovenAt) -> Vec<(String, String)> {
        newest
            .elsewhere
            .iter()
            .map(|(name, newer_ms)| {
                let when = if *newer_ms > 0 {
                    self.when(*newer_ms)
                } else {
                    String::new()
                };
                (name.clone(), when)
            })
            .collect()
    }

    fn replace_body(&self, here: &wire::VaultHere) -> String {
        let mut said = vec![fill(
            &words::other_body(self.locale),
            &[("device", &here.device)],
        )];
        if let Some(newest) = self.unproven.first() {
            said.extend(states::elsewhere_said(self.locale, &self.elsewhere(newest)));
        }
        said.join(" ")
    }

    /// The vault here in the app's words: its name, or what it holds. A Locker item is not spoken of.
    fn replaced(&self, here: &wire::VaultHere) -> String {
        let what = if here.name.is_empty() {
            let mut said: Vec<_> = (here.held.iter())
                .filter(|held| SAID_KINDS.contains(&held.kind.as_str()) && held.count > 0)
                .collect();
            said.sort_by_key(|held| std::cmp::Reverse(held.count));
            let counted = said.into_iter().take(SAID_AT_MOST);
            counted
                .map(|held| crate::room::trash::count_of(&held.kind, held.count))
                .collect::<Vec<_>>()
                .join(", ")
        } else {
            here.name.clone()
        };
        if what.is_empty() {
            return what;
        }
        fill(&words::other_here(self.locale), &[("what", &what)])
    }

    fn first_body(&self, here: &wire::VaultHere) -> String {
        use wire::vault_here::Stop;
        match (here.stop(), here.items) {
            (Stop::NoBackup, _) => words::first_body_none(self.locale),
            (Stop::KeyNotSaved, _) => words::first_key_body(self.locale),
            _ if here.read_only => words::first_body_moved(self.locale),
            (_, Some(items)) if here.left_out => words::first_body_videos(self.locale, items),
            (_, Some(items)) => words::first_body(self.locale, items),
            (_, None) => words::first_body_some(self.locale),
        }
    }

    fn first_action(&self, here: &wire::VaultHere) -> String {
        use wire::vault_here::Stop;
        match here.stop() {
            Stop::NoBackup => words::first_action_none(self.locale),
            Stop::KeyNotSaved => words::show_again_primary(self.locale),
            _ if here.left_out || here.read_only => words::first_action_open(self.locale),
            _ => words::first_action(self.locale),
        }
    }

    fn unproven_rows(&self) -> Vec<wire::WordsOfferRow> {
        let found = self
            .unproven
            .first()
            .map(|newest| (newest.taken_at_ms, newest.bytes))
            .or_else(|| self.older_ms.map(|at| (at, 0)));
        found
            .map(|(taken_at_ms, bytes)| wire::WordsOfferRow {
                title: self.when(taken_at_ms),
                detail: if bytes > 0 {
                    claim::bytes(bytes)
                } else {
                    String::new()
                },
                opens: false,
                icon: "Clock".to_owned(),
            })
            .into_iter()
            .collect()
    }

    fn unsent_body(&self) -> String {
        let counted = self
            .unsent
            .iter()
            .map(|local| local.items)
            .sum::<Option<u64>>();
        match counted {
            Some(items) => words::unsent_body(self.locale, items),
            None => words::unsent_body_some(self.locale),
        }
    }

    fn device_name(&self) -> String {
        self.device
            .clone()
            .filter(|name| !name.is_empty())
            .or_else(|| self.known().map(str::to_owned))
            .or_else(|| device_of(&self.endpoint))
            .unwrap_or_else(|| words::unsent_device(self.locale))
    }

    fn unsent_rows(&self) -> Vec<wire::WordsOfferRow> {
        let Some(local) = self.unsent.first() else {
            return Vec::new();
        };
        vec![wire::WordsOfferRow {
            title: self.device_name(),
            detail: fill(
                &words::unsent_row(self.locale),
                &[("date", &self.when(local.taken_at_ms))],
            ),
            opens: false,
            ..wire::WordsOfferRow::default()
        }]
    }

    fn offer_body(&self) -> String {
        if !self.unsent.is_empty() {
            return self.unsent_body();
        }
        if !self.unproven.is_empty() {
            return self.unproven_body();
        }
        let Some(offer) = self.offers.first() else {
            return String::new();
        };
        let days =
            u64::try_from((offer.newest_taken_at_ms - offer.offered_taken_at_ms) / 86_400_000)
                .unwrap_or(0);
        let older = if days < 1 {
            words::offer_under_a_day(self.locale)
        } else {
            words::offer_days_older(self.locale, days)
        };
        fill(
            &words::offer_body(self.locale),
            &[
                ("device", &offer.device),
                ("date", &self.when(offer.offered_taken_at_ms)),
                ("older", &older),
            ],
        )
    }

    fn offer_action(&self) -> String {
        let Some(offer) = self.offers.first() else {
            return String::new();
        };
        // The day alone: the button is short, and the line above it says the hour.
        let day = self.when(offer.offered_taken_at_ms);
        let day = day.split(" · ").next().unwrap_or_default();
        fill(&words::offer_action(self.locale), &[("date", day)])
    }

    fn restore_steps(&self) -> Vec<wire::WordsRestoreStep> {
        let locale = self.locale;
        let (detail, milli) = match self.records {
            Some((done, total)) => (
                fill(
                    &words::restore_records_value(locale),
                    &[
                        ("done", &megabytes(done, total).0),
                        ("total", &megabytes(done, total).1),
                    ],
                ),
                if total > 0 {
                    u32::try_from(done.saturating_mul(1000) / total).unwrap_or(1000)
                } else {
                    0
                },
            ),
            None => (String::new(), 0),
        };
        vec![
            wire::WordsRestoreStep {
                title: words::restore_key_label(locale),
                badge: words::restore_key_opened(locale),
                icon: "Key".to_owned(),
                room: Some(room_bar(ROOM_A, RoomProgress::Done)),
                ..wire::WordsRestoreStep::default()
            },
            wire::WordsRestoreStep {
                title: words::restore_records_label(locale),
                detail,
                badge: words::restore_step_now(locale),
                icon: "FileText".to_owned(),
                active: true,
                bar: true,
                milli,
                room: Some(room_bar(ROOM_B, RoomProgress::Next)),
            },
            wire::WordsRestoreStep {
                title: words::restore_previews_label(locale),
                detail: words::restore_previews_detail(locale),
                badge: words::restore_step_next(locale),
                icon: "Grid".to_owned(),
                room: Some(room_bar(ROOM_C, RoomProgress::Pending)),
                ..wire::WordsRestoreStep::default()
            },
            wire::WordsRestoreStep {
                title: words::restore_originals_label(locale),
                detail: words::restore_originals_detail(locale),
                badge: words::restore_step_then(locale),
                icon: "Image".to_owned(),
                room: Some(room_bar(ROOM_D, RoomProgress::Pending)),
                ..wire::WordsRestoreStep::default()
            },
        ]
    }

    fn offer_rows(&self) -> Vec<wire::WordsOfferRow> {
        let Some(offer) = self.offers.first() else {
            return Vec::new();
        };
        vec![
            wire::WordsOfferRow {
                title: offer.device.clone(),
                detail: fill(
                    &words::offer_wont_open(self.locale),
                    &[("date", &self.when(offer.newest_taken_at_ms))],
                ),
                opens: false,
                ..wire::WordsOfferRow::default()
            },
            wire::WordsOfferRow {
                title: offer.device.clone(),
                detail: fill(
                    &words::offer_opens(self.locale),
                    &[("date", &self.when(offer.offered_taken_at_ms))],
                ),
                opens: true,
                ..wire::WordsOfferRow::default()
            },
        ]
    }

    /// The backup device a stopped restore names, and what it came to.
    fn stopped_rows(&self, why: Stopped) -> Vec<wire::WordsOfferRow> {
        let locale = self.locale;
        vec![wire::WordsOfferRow {
            title: self.device_name(),
            detail: match why {
                Stopped::None => words::stopped_none_detail(locale),
                Stopped::Newer => words::stopped_newer_detail(locale),
                Stopped::Unfinished => words::stopped_unfinished_detail(locale),
                Stopped::First => return Vec::new(),
            },
            opens: false,
            ..wire::WordsOfferRow::default()
        }]
    }

    fn of_device(&self, sentence: &str) -> String {
        fill(sentence, &[("device", &self.device_name())])
    }

    /// What the restore needs beside the key, and what it replaces on this phone.
    fn needs(&self, plain: String) -> String {
        let need = match self.known() {
            Some(device) => fill(
                &words::restore_known_body(self.locale),
                &[("device", device)],
            ),
            None => plain,
        };
        if self.here.vault {
            format!("{need} {}", words::restore_replaces(self.locale))
        } else {
            need
        }
    }

    fn notice_text(&self) -> String {
        let locale = self.locale;
        match self.notice {
            Notice::None => String::new(),
            Notice::Unreachable => self.of_device(&words::restore_unreachable(locale)),
            Notice::WrongCode => crate::strings::pairing::not_taken(locale),
            Notice::CodeNotFound => crate::strings::pairing::not_found(locale),
            Notice::NothingHeld if self.purpose == Purpose::RestoreHeld => {
                self.of_device(&words::restore_held_nothing(locale))
            }
            Notice::NothingHeld => self.of_device(&words::restore_nothing_held(locale)),
            Notice::NewerHere => words::restore_newer_here(locale),
            Notice::NotTaken => self.of_device(&words::restore_not_taken(locale)),
            Notice::DidNotCheck => words::restore_did_not_check(locale),
            Notice::Refusal(Refusal::NotAPhrase) => words::not_a_phrase(locale),
            Notice::Refusal(Refusal::DifferentWords) => words::different_words(locale),
            Notice::Refusal(Refusal::StoreUnavailable) => words::read_key_failed(locale),
            Notice::Refusal(Refusal::StoreRefused) => words::keep_failed(locale),
            Notice::RekeyNone => words::rekey_none(locale),
            Notice::PhotoUnread => words::pair_photo_unread(locale),
            Notice::Owner => self.owner_line.clone(),
        }
    }

    /// Every word the screen says, for the phase.
    fn render(&self) -> wire::WordsEnterState {
        let locale = self.locale;
        let phase = self.phase;
        let rekey = self.purpose == Purpose::Rekey;
        // WHICH DOOR opened the re-key; an unnamed one is Locker's, the first.
        let from_pairing = rekey && self.origin == Origin::Pairing;
        let held = self.purpose == Purpose::RestoreHeld;
        let done = phase == Phase::Done;
        // A RESTORE IS RUNNING (#1209, R3): the vault opens when its records are back, then the
        // previews, then the originals, newest first, in the background.
        let restoring_now = phase == Phase::Working && !rekey && !self.loading;
        let coming_back = restoring_now && (self.records.is_some() || self.agreed.is_some());
        if self.loading {
            return wire::WordsEnterState {
                phase: Phase::Working as i32,
                ..wire::WordsEnterState::default()
            };
        }
        // THE FORM IS GONE WHILE THE RESTORE RUNS (BA-9); a re-key keeps its words on screen.
        let grid = !held
            && !self.finished
            && (phase == Phase::Entering || (phase == Phase::Working && rekey));
        let wrong = self.wrong();
        let cells = if grid {
            self.cells
                .iter()
                .enumerate()
                .map(|(at, typed)| {
                    let judged = self
                        .verdict
                        .as_ref()
                        .and_then(|verdict| verdict.cells.get(at));
                    let spoken = fill(&words::word_prompt(locale), &[("n", &(at + 1).to_string())]);
                    wire::WordEntry {
                        position: u32::try_from(at + 1).unwrap_or(u32::MAX),
                        typed: typed.clone(),
                        mark: if typed.trim().is_empty() {
                            wire::word_entry::Mark::Empty
                        } else if judged.is_some_and(|cell| cell.known) {
                            wire::word_entry::Mark::Known
                        } else if wrong != Some(at)
                            && judged.is_some_and(|cell| !cell.suggestions.is_empty())
                        {
                            wire::word_entry::Mark::Typing
                        } else {
                            wire::word_entry::Mark::Unknown
                        } as i32,
                        suggestions: if typed.trim().is_empty() {
                            Vec::new()
                        } else {
                            judged
                                .map(|cell| cell.suggestions.clone())
                                .unwrap_or_default()
                        },
                        accessibility_label: spoken,
                    }
                })
                .collect()
        } else {
            Vec::new()
        };
        // DONE IS A RE-KEY'S: a restore finishes the screen instead.
        let offering = phase == Phase::Offer;
        let asking = !self.unproven.is_empty();
        let unsent = offering && !self.unsent.is_empty();
        let stopped = self.stopped.filter(|_| phase == Phase::Stopped);
        let replace = self.vault_here.as_deref().filter(|_| offering);
        let first = self
            .vault_here
            .as_deref()
            .filter(|_| stopped == Some(Stopped::First));
        let title = if replace.is_some() {
            words::other_title(locale)
        } else if let Some(here) = first {
            if here.stop() == wire::vault_here::Stop::KeyNotSaved {
                words::first_key_title(locale)
            } else {
                words::first_title(locale)
            }
        } else if let Some(why) = stopped {
            match why {
                Stopped::Newer => words::stopped_newer_title(locale),
                Stopped::None | Stopped::Unfinished | Stopped::First => {
                    words::stopped_none_title(locale)
                }
            }
        } else if unsent {
            words::unsent_title(locale)
        } else if offering && asking {
            crate::strings::custody::ask_title(locale)
        } else if offering {
            words::offer_title(locale)
        } else if done {
            words::rekeyed_title(locale)
        } else if rekey {
            words::rekey_title(locale)
        } else if coming_back {
            words::restoring_records_title(locale)
        } else if held || restoring_now {
            words::restore_held_title(locale)
        } else {
            words::restore_title(locale)
        };
        let body = if let Some(here) = replace {
            self.replace_body(here)
        } else if let Some(here) = first {
            self.first_body(here)
        } else if let Some(why) = stopped {
            match why {
                Stopped::None => words::stopped_none_body(locale),
                Stopped::Newer => words::stopped_newer_body(locale),
                Stopped::Unfinished | Stopped::First => words::restore_unfinished(locale),
            }
        } else if offering {
            self.offer_body()
        } else if done && from_pairing {
            words::rekeyed_pair_body(locale)
        } else if done {
            words::rekeyed_body(locale)
        } else if from_pairing {
            words::rekey_pair_body(locale)
        } else if rekey {
            words::rekey_body(locale)
        } else if coming_back {
            words::restoring_records_body(locale)
        } else if restoring_now {
            words::restoring_body(locale)
        } else if held {
            self.needs(words::restore_held_body(locale))
        } else {
            self.needs(words::restore_body(locale))
        };
        let entering = phase == Phase::Entering;
        let primary = match phase {
            Phase::Entering if self.offer_restore => words::rekey_none_action(locale),
            Phase::Entering if rekey => words::rekey_primary(locale),
            Phase::Entering => words::restore_primary(locale),
            Phase::Done => words::done(locale),
            Phase::Offer if replace.is_some() => words::other_action(locale),
            Phase::Stopped => first.map_or_else(String::new, |here| self.first_action(here)),
            Phase::Offer if unsent => words::unsent_action(locale),
            Phase::Offer if asking => crate::strings::custody::ask_restore_action(locale),
            Phase::Offer => self.offer_action(),
            _ => String::new(),
        };
        // THE SCAN IS DRAWN WHEREVER THE CODE'S FIELD IS, and only while entering.
        let takes_code = self.restores() && entering && self.known().is_none();
        let notice = if self.notice == Notice::None {
            if entering && !held {
                self.verdict_notice()
            } else {
                String::new()
            }
        } else {
            self.notice_text()
        };
        wire::WordsEnterState {
            courtyard: (coming_back).then(|| courtyard(ROOM_A, ROOM_B)),
            footer: if coming_back {
                words::restoring_records_footer(locale)
            } else {
                replace.map_or_else(String::new, |here| self.replaced(here))
            },
            phase: phase as i32,
            origin: if rekey {
                self.origin as i32
            } else {
                Origin::Unspecified as i32
            },
            // NOTHING SECRET IS ON A HELD-SEED RESTORE: no word, no seed.
            secure: grid,
            title: title.clone(),
            body,
            cells,
            // THE CODE'S FIELD IS DRAWN WHEREVER THE PRIMARY RESTORES (#1080
            // A23): every restore, and the re-key that offers one instead.
            endpoint_label: if takes_code {
                words::endpoint_prompt(locale)
            } else {
                String::new()
            },
            endpoint_placeholder: if takes_code {
                crate::strings::pairing::paste_label(locale)
            } else {
                String::new()
            },
            code_slots: if takes_code && !self.scanned() { 8 } else { 0 },
            scanned_label: if takes_code && self.scanned() {
                words::restore_scanned(locale)
            } else {
                String::new()
            },
            scanned_device: if takes_code && self.scanned() {
                device_of(&self.endpoint).unwrap_or_default()
            } else {
                String::new()
            },
            wrong_position: wrong
                .filter(|_| grid)
                .and_then(|at| u32::try_from(at + 1).ok())
                .unwrap_or_default(),
            endpoint: if takes_code && !self.scanned() {
                self.endpoint.clone()
            } else {
                String::new()
            },
            scan_label: if takes_code {
                words::pair_scan(locale)
            } else {
                String::new()
            },
            scan_camera: takes_code && self.camera,
            photo_label: if takes_code && self.camera {
                words::pair_photo(locale)
            } else {
                String::new()
            },
            primary_enabled: match phase {
                Phase::Entering if self.restores() && !self.device_ready() => false,
                Phase::Entering => held || self.offer_restore || self.valid(),
                Phase::Done | Phase::Offer => true,
                Phase::Stopped => first.is_some(),
                _ => false,
            },
            primary_label: primary,
            primary_destructive: unsent,
            offer_rows: match stopped {
                Some(why) => self.stopped_rows(why),
                None if unsent => self.unsent_rows(),
                None if replace.is_some() || offering && asking => self.unproven_rows(),
                None if offering => self.offer_rows(),
                None => Vec::new(),
            },
            steps: if coming_back {
                self.restore_steps()
            } else {
                Vec::new()
            },
            another_label: if (offering && !unsent && replace.is_none())
                || stopped.is_some_and(|why| !matches!(why, Stopped::Newer | Stopped::First))
            {
                words::offer_another(locale)
            } else if entering && self.restores() && self.known().is_some() {
                words::restore_use_code(locale)
            } else {
                String::new()
            },
            secondary_label: if stopped.is_some() && first.is_none() {
                words::stopped_close(locale)
            } else if entering || offering || restoring_now || first.is_some() {
                words::cancel(locale)
            } else {
                String::new()
            },
            progress: if phase == Phase::Working && !(coming_back) {
                if rekey {
                    words::rekeying(locale)
                } else {
                    words::restoring(locale)
                }
            } else {
                String::new()
            },
            words_label: if held && entering && self.known().is_none() {
                words::restore_held_words(locale)
            } else {
                String::new()
            },
            held_found: if held && entering {
                words::restore_held_found(locale)
            } else {
                String::new()
            },
            held_place: if held && entering {
                words::restore_held_here(locale)
            } else {
                String::new()
            },
            accessibility_label: [title.as_str(), notice.as_str()]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(". "),
            notice,
            finished: self.finished,
        }
    }
}

impl Screen for Enter {
    fn update(&mut self, event: wire::ScreenEvent, ctx: &Ctx) -> Vec<wire::Effect> {
        self.locale = ctx.locale();
        self.zone = ctx.zone().to_owned();
        self.cycle = ctx.hour_cycle();
        if self.finished {
            return Vec::new();
        }
        match event.kind {
            Some(E::Appeared(_)) if !self.started => {
                self.started = true;
                if self.purpose == Purpose::Rekey {
                    return Vec::new();
                }
                // WHICH SEEDS THE KEYCHAIN CARRIED decides the grid: read the
                // stores before drawing it.
                self.loading = true;
                self.begin(Job::reload(), ctx)
            }
            Some(E::EffectResult(result)) => {
                use wire::effect_result::Outcome as O;
                if self.gate.asking() {
                    let checked = match &result.outcome {
                        Some(O::OwnerChecked(checked)) => Some(*checked),
                        // The prompt itself errored: the same as not recognised.
                        Some(O::Failed(_)) => Some(wire::OwnerChecked {
                            outcome: wire::owner_checked::Outcome::Failed as i32,
                            ..Default::default()
                        }),
                        _ => None,
                    };
                    if let Some(checked) = checked {
                        return self.checked(&checked, ctx);
                    }
                }
                self.answered(&result, ctx)
            }
            Some(E::Left(_)) => {
                self.going = None;
                self.gate.cancel()
            }
            Some(E::OffThreadDone(done)) => self.off_thread(&done, ctx),
            Some(E::WordsEnter(event)) => self.event(event, ctx),
            _ => Vec::new(),
        }
    }

    fn view(&self, _ctx: &Ctx) -> wire::ViewState {
        wire::ViewState {
            kind: Some(wire::view_state::Kind::WordsEnter(self.render())),
            ..wire::ViewState::default()
        }
    }
}

/// What is back and the whole, in megabytes: a small vault counts tenths, or its count would stand
/// at 0 while the bar moves.
fn megabytes(done: u64, total: u64) -> (String, String) {
    if total < 10_000_000 {
        let tenths = |n: u64| format!("{}.{}", n / 10, n % 10);
        (tenths(done / 100_000), tenths(total.div_ceil(100_000)))
    } else {
        (
            (done / 1_000_000).to_string(),
            total.div_ceil(1_000_000).to_string(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_vault_counts_tenths_of_a_megabyte_as_it_comes_back() {
        let said = |done, total| megabytes(done, total);
        assert_eq!(said(700_000, 1_600_000), ("0.7".into(), "1.6".into()));
        assert_eq!(said(38_000_000, 120_000_000), ("38".into(), "120".into()));
    }

    fn yes() -> wire::RestoreConsent {
        wire::RestoreConsent {
            index: 0,
            vault_id: "ab".repeat(32),
            newest_root: vec![1; 32],
            selected_root: vec![2; 32],
        }
    }

    /// **#1301.** Replace anyway keeps the yes given to an older or unproven backup: the core asks
    /// for both, so a restore that forgot the first would go round the two stops for ever.
    #[test]
    fn replace_anyway_keeps_the_yes_to_the_backup_and_is_itself_used_once() {
        for purpose in [Purpose::Restore, Purpose::RestoreHeld] {
            for older in [false, true] {
                let mut enter = Enter::new(
                    VaultSecrets::new(),
                    KeeperSlot::default(),
                    purpose,
                    Origin::Unspecified,
                );
                enter.phase = Phase::Working;
                enter.restored(if older {
                    Restored::Offer(vec![door::OfferAt {
                        consent: Some(yes()),
                        ..Default::default()
                    }])
                } else {
                    Restored::Unproven(vec![door::UnprovenAt {
                        consent: Some(yes()),
                        ..Default::default()
                    }])
                });
                let first = enter.go_ahead().answers();
                let agreed = wire::RestoreRequest {
                    use_older: older,
                    confirm_unproven: !older,
                    consents: vec![yes()],
                    ..Default::default()
                };
                assert_eq!(first, agreed);

                let replace = wire::UnsentConsent {
                    index: 0,
                    vault_id: "ab".repeat(32),
                    incoming_root: vec![2; 32],
                    local_writes: 7,
                };
                enter.restored(Restored::Unsent(vec![door::UnsentAt {
                    consent: Some(replace.clone()),
                    index: 0,
                    items: Some(3),
                    taken_at_ms: 1_000,
                    device: String::new(),
                }]));
                let second = enter.go_ahead().answers();
                assert_eq!(
                    second,
                    wire::RestoreRequest {
                        replace_unsent: vec![replace],
                        ..agreed
                    }
                );
                assert!(enter.unsent.is_empty(), "nothing is left to permit a retry");
            }
        }
    }
}
