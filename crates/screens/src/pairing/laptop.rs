//! `pair.laptop`: PAIR THIS PHONE'S VAULT WITH ONE OF THE MEMBER'S GATEWAYS
//! (#1080; #1047 E4), as a screen.
//!
//! The gateway prints a pairing payload (`centraid-gateway pair`): a square to
//! scan and the same text to paste, carrying its addresses, its certificate's
//! fingerprint and a one-use secret. The core connects with that pin, pairs, and
//! keeps the gateway as one more backup destination; the screen shows the
//! gateway's label and address and the pairing's safety number, and the
//! comparison is the member's (seam contract A7).
//!
//! **Only a KEYED vault can pair.** A pairing is signed for by the vault's
//! identity key, which only a core opened with the seed holds; an unkeyed vault
//! is sent to its words first ([`Phase::NeedsWords`] with a door to the re-key)
//! rather than refused by a core error a member cannot act on. A phone with no
//! vault is told to make one.

use centraid_api_proto::core_v1 as wire;
use wire::pair_laptop_state::Phase;

use super::door::{self, Answer, Refusal, Source, Verdict};
use crate::custody::secrets::{self, VaultSecrets};
use crate::screen::{Ctx, Screen};
use crate::strings::{Locale, fill, pairing as words, shared};

/// The tag the pairing's off-thread answer comes back under.
pub(super) const PAIR_TAG: &str = "pair";
/// The tag "They don’t match" comes back under.
pub(super) const FORGET_TAG: &str = "pair.forget";

/// What the shell is told once a pairing landed, so the Backup screen reads the
/// new destination at once.
pub const ANNOUNCE_PAIRED: &str = "backup.destinations";

#[must_use]
pub fn build(route: &wire::Route, secrets: &VaultSecrets) -> Option<Box<dyn Screen>> {
    let args = match &route.args {
        Some(wire::route::Args::PairLaptop(args)) => *args,
        _ => wire::PairLaptopRoute::default(),
    };
    Some(Box::new(Laptop {
        secrets: secrets.clone(),
        guide: args.guide,
        from_backup: args.guide,
        from_settings: args.from_settings,
        ..Laptop::default()
    }))
}

/// Numbers every attempt of this process, so a stop never ends another screen's.
static ATTEMPTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// The pairing code's secret is spent on first use, and the code is still never
/// printed: this type has no `Debug`.
struct Laptop {
    phase: Phase,
    /// The pairing-code field: the 8-character short code.
    code: String,
    /// What the last attempt sent, kept so a grant round trip repeats it.
    source: Option<Source>,
    answer: Option<Answer>,
    /// Where the token a pairing mints is kept (E12).
    secrets: VaultSecrets,
    /// The token writes asked of the device store, whose answer is read back (a refusal rolls the
    /// cache's early copy back).
    writes: Vec<wire::SecretOp>,
    grants: Option<secrets::GrantStorage>,
    notice: String,
    /// NEEDS_WORDS because the vault opened without its words, so re-key is the
    /// way on.
    rekey: bool,
    /// FAILED, AND NO ATTEMPT WOULD CHANGE IT: the gateway answered
    /// `VAULT_MOVED`. The screen draws the sentence and Done, with no field, no
    /// scan and no Try again.
    barred: bool,
    finished: bool,
    /// The code field is out.
    typing: bool,
    /// The setup guide stands over the page.
    guide: bool,
    /// The guide is what Backup opened, so leaving the guide leaves the page.
    from_backup: bool,
    from_settings: bool,
    /// The attempt in hand, for the core to stop.
    attempt: u64,
    /// Cancel was pressed and the core has not answered yet.
    stopping: bool,
    /// "They don’t match" is being acted on.
    forgetting: bool,
}

impl Default for Laptop {
    fn default() -> Self {
        Self {
            phase: Phase::Unspecified,
            code: String::new(),
            source: None,
            answer: None,
            secrets: VaultSecrets::default(),
            writes: Vec::new(),
            grants: None,
            notice: String::new(),
            rekey: false,
            barred: false,
            finished: false,
            typing: false,
            guide: false,
            from_backup: false,
            from_settings: false,
            attempt: 0,
            stopping: false,
            forgetting: false,
        }
    }
}

/// THE TEXT, AS THE CORE WILL READ IT. Trimmed, and the terminal's own `pair`
/// label dropped when the member pasted the whole printed line. Nothing else:
/// the ticket's shape is the core's to judge (`centraid_identity::ticket`), and
/// a second parser here would disagree with it the day either changed.
#[must_use]
pub fn ticket_of(payload: &str) -> String {
    let trimmed = payload.trim();
    let label = "pair";
    match trimmed.strip_prefix(label) {
        Some(rest) if rest.chars().next().is_some_and(char::is_whitespace) => {
            rest.trim().to_owned()
        }
        _ => trimmed.to_owned(),
    }
}

/// THE CODE AS THE CORE WILL READ IT: 8 letters and numbers, spaces and a hyphen dropped.
/// Which 8 characters are a real code is the core's to judge; this only tells a code from
/// something else a member pasted, so no sentence has to name the wrong form's contents.
pub(crate) fn code_of(typed: &str) -> Option<String> {
    let kept: Vec<char> = typed
        .chars()
        .filter(|c| *c != '-' && !c.is_whitespace())
        .collect();
    if kept.len() == 8 && kept.iter().all(char::is_ascii_alphanumeric) {
        let mut code: String = kept.iter().map(char::to_ascii_uppercase).collect();
        code.insert(4, '-');
        Some(code)
    } else {
        None
    }
}

/// THE CODE AS IT IS TYPED: upper case, `O` read as `0` and `I`/`L` as `1`, anything outside the
/// Crockford alphabet dropped, at most 8 characters, a hyphen after the fourth. The core reads the
/// same forgiveness (`ShortCode::parse`); this only keeps the field looking like `XXXX-XXXX`.
pub(crate) fn code_shown(typed: &str) -> String {
    let mut shown = String::with_capacity(9);
    let mut count = 0;
    for c in typed.chars().map(|c| c.to_ascii_uppercase()) {
        let c = match c {
            'O' => '0',
            'I' | 'L' => '1',
            other => other,
        };
        if !c.is_ascii_alphanumeric() || c == 'U' {
            continue;
        }
        if count == 8 {
            break;
        }
        if count == 4 {
            shown.push('-');
        }
        shown.push(c);
        count += 1;
    }
    shown
}

/// The full pairing text is a JSON object; a pasted one is paired at once.
pub(crate) fn is_text(typed: &str) -> bool {
    let text = ticket_of(typed);
    text.starts_with('{') && text.ends_with('}')
}

/// Whether the foreground vault can pair.
enum Readiness {
    Ready,
    NeedsWords,
    NoVault,
}

impl Laptop {
    fn readiness(ctx: &Ctx) -> Readiness {
        // The core's one statement of "this core holds the vault's keys" rides
        // every session answer; no vault at all is a refusal.
        match ctx.keyed() {
            Ok(true) => Readiness::Ready,
            Ok(false) => Readiness::NeedsWords,
            Err(_) => Readiness::NoVault,
        }
    }

    /// The field is drawn, and so typing, scanning and Primary mean something.
    /// A BARRED REFUSAL HAS NO FIELD TO TYPE IN OR SCAN INTO.
    fn waiting(&self) -> bool {
        matches!(self.phase, Phase::Waiting | Phase::Failed) && !self.barred
    }

    fn assess(&mut self, ctx: &Ctx) {
        if self.phase != Phase::Unspecified {
            return;
        }
        let locale = ctx.locale();
        match Self::readiness(ctx) {
            Readiness::Ready => self.phase = Phase::Waiting,
            Readiness::NeedsWords => {
                self.phase = Phase::NeedsWords;
                self.notice = words::needs_words(locale);
                self.rekey = true;
            }
            Readiness::NoVault => {
                self.phase = Phase::NeedsWords;
                self.notice = words::no_vault(locale);
            }
        }
    }

    fn pair(&mut self, ctx: &Ctx) {
        let locale = ctx.locale();
        let source = if self.code.trim().is_empty() {
            self.phase = Phase::Waiting;
            self.notice = words::empty(locale);
            return;
        } else if let Some(code) = code_of(&self.code) {
            Source::Code(code)
        } else {
            self.phase = Phase::Waiting;
            self.notice = words::code_malformed(locale);
            return;
        };
        self.send(ctx, source);
    }

    fn send(&mut self, ctx: &Ctx, source: Source) {
        self.phase = Phase::Pairing;
        self.stopping = false;
        self.attempt = ATTEMPTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.notice.clear();
        door::pair(ctx, self.attempt, &source, Vec::new());
        self.source = Some(source);
    }

    /// Cancel while pairing: the page stays until the core has answered, because a code already
    /// sent may still land, and a pairing the member never compared must not.
    fn stop(&mut self, ctx: &Ctx) {
        if std::mem::replace(&mut self.stopping, true) {
            return;
        }
        if self.grants.take().is_some() {
            self.stopped();
        } else {
            let _ = ctx.vault(door::stop(self.attempt));
        }
    }

    fn stopped(&mut self) {
        self.phase = Phase::Waiting;
        self.stopping = false;
        self.notice.clear();
    }

    fn answered(&mut self, ctx: &Ctx, locale: Locale, verdict: Verdict) -> Vec<wire::Effect> {
        if self.phase != Phase::Pairing {
            return Vec::new();
        }
        match verdict {
            Verdict::Refused(Refusal::Stopped) => {
                self.stopped();
                Vec::new()
            }
            Verdict::Prepare(_) if self.stopping => {
                self.stopped();
                Vec::new()
            }
            Verdict::Prepare(tokens) => {
                let grants = secrets::GrantStorage::new(tokens);
                let effect = grants.effect();
                self.grants = Some(grants);
                vec![effect]
            }
            // EACH REFUSAL ITS OWN SENTENCE (#1047 E5): a code the gateway did
            // not take wants a new code, not a gateway woken up.
            Verdict::Refused(because) => {
                self.phase = Phase::Failed;
                self.stopping = false;
                self.notice = match because {
                    Refusal::Unreachable | Refusal::Stopped => words::unreachable(locale),
                    Refusal::NotACode => words::not_a_code(locale),
                    Refusal::NotTaken => words::not_taken(locale),
                    Refusal::NotFound => words::not_found(locale),
                    Refusal::Moved => words::moved(locale),
                };
                // A MOVED VAULT IS THE ONE REFUSAL NO SECOND ATTEMPT CHANGES:
                // another phone holds the writer epoch, so the same pairing, or
                // a fresh code, is answered the same way. The screen says so
                // and offers nothing to retry.
                self.barred = because == Refusal::Moved;
                Vec::new()
            }
            // A PAIRING WITH NOTHING TO COMPARE IS NOT ONE A MEMBER CAN CHECK,
            // so it is refused rather than shown: the core answers an empty
            // safety number when it could not make one.
            Verdict::Paired(answer) => {
                if answer.safety_number.trim().is_empty() {
                    self.phase = Phase::Failed;
                    self.notice = words::nothing_to_compare(locale);
                    Vec::new()
                } else {
                    self.phase = Phase::Paired;
                    self.stopping = false;
                    self.code.clear();
                    self.source = None;
                    // THE TOKEN IS KEPT IN THE DEVICE STORE (E12): the core holds it in memory only,
                    // so a process that dies after this would otherwise ask to pair again.
                    let writes = self.secrets.token_writes(&answer.tokens);
                    self.answer = Some(answer);
                    self.notice.clear();
                    // THE FIRST BACKUP TO THIS GATEWAY STARTS NOW: a pairing writes no vault table, so
                    // nothing else would run a pass until the next launch.
                    self.secrets
                        .conductor()
                        .ask(ctx, wire::pass_asked::Ask::Paired);
                    let mut effects = vec![announce(ANNOUNCE_PAIRED)];
                    if !writes.is_empty() {
                        self.writes.clone_from(&writes);
                        effects.push(secrets::effect(writes));
                    }
                    effects
                }
            }
        }
    }

    fn scan(ctx: &Ctx) -> Vec<wire::Effect> {
        vec![wire::Effect {
            kind: Some(wire::effect::Kind::ScanCode(wire::ScanCode {
                photo_label: words::photo(ctx.locale()),
            })),
        }]
    }

    /// "They don’t match": the pairing is forgotten, and revoked on the device when it answers.
    fn mismatch(&mut self, ctx: &Ctx) {
        if self.phase != Phase::Paired || self.forgetting {
            return;
        }
        if let Some(answer) = &self.answer {
            self.forgetting = true;
            self.notice.clear();
            door::forget(ctx, &answer.gateway_id);
        }
    }

    fn forgot(&mut self, ctx: &Ctx, forgot: &door::Forgot) -> Vec<wire::Effect> {
        if !std::mem::take(&mut self.forgetting) {
            return Vec::new();
        }
        let locale = ctx.locale();
        if !forgot.forgotten {
            self.notice = words::mismatch_failed(locale);
            return Vec::new();
        }
        self.phase = Phase::Mismatch;
        self.answer = None;
        self.notice = if forgot.revoked {
            words::mismatch_body(locale)
        } else {
            words::mismatch_unrevoked(locale)
        };
        let mut effects = vec![announce(ANNOUNCE_PAIRED)];
        if let Some((vault_id, gateway_id)) = &forgot.forget_token {
            let ops = self.secrets.token_delete(vault_id, gateway_id);
            if !ops.is_empty() {
                self.writes.clone_from(&ops);
                effects.push(secrets::effect(ops));
            }
        }
        effects
    }

    fn primary(&mut self, ctx: &Ctx) -> Vec<wire::Effect> {
        if self.guide {
            self.guide = false;
            self.from_backup = false;
            return Vec::new();
        }
        match self.phase {
            // A BARRED REFUSAL'S ONE KEY IS DONE: pairing again would be
            // refused the same way, so there is nothing to send.
            Phase::Waiting | Phase::Failed => {
                if self.barred {
                    self.finished = true;
                } else if self.typing {
                    self.pair(ctx);
                } else {
                    return Self::scan(ctx);
                }
            }
            Phase::Paired if !self.forgetting => {
                self.finished = true;
                if let Some(answer) = &self.answer {
                    ctx.post(
                        crate::backup::HOME,
                        wire::ScreenEvent {
                            kind: Some(wire::screen_event::Kind::BackupHome(
                                wire::BackupHomeEvent {
                                    kind: Some(wire::backup_home_event::Kind::Paired(
                                        wire::backup_home_event::Paired {
                                            label: device_label(ctx.locale(), answer),
                                            from_settings: self.from_settings,
                                        },
                                    )),
                                },
                            )),
                        },
                    );
                }
            }
            Phase::NeedsWords => self.finished = true,
            Phase::Mismatch => {
                self.phase = Phase::Waiting;
                self.notice.clear();
                self.typing = false;
            }
            _ => {}
        }
        Vec::new()
    }

    fn typed(&mut self, ctx: &Ctx, text: String) {
        if !self.waiting() {
            return;
        }
        self.phase = Phase::Waiting;
        self.notice.clear();
        // A PASTED PAIRING TEXT IS A DELIBERATE ACT, like a scan: it pairs at once and never shows
        // in the code field.
        if is_text(&text) {
            self.code.clear();
            self.send(ctx, Source::Text(ticket_of(&text)));
        } else {
            self.code = code_shown(&text);
        }
    }

    fn scanned(&mut self, ctx: &Ctx, text: String) {
        if !self.waiting() {
            return;
        }
        if text.trim().is_empty() {
            // A PHOTO WITH NO SQUARE spends nothing: the field keeps what was
            // typed and the sentence says what to do instead.
            self.phase = Phase::Waiting;
            self.notice = words::photo_unread(ctx.locale());
        } else {
            self.send(ctx, Source::Text(ticket_of(&text)));
        }
    }
}

/// The command a member runs on the backup device, drawn as a terminal line. A
/// literal they type, not a sentence they read, so it is not a catalogue string.
const COMMAND: &str = "centraid-gateway pair";

fn announce(topic: &str) -> wire::Effect {
    wire::Effect {
        kind: Some(wire::effect::Kind::Announce(wire::Announce {
            topic: topic.to_owned(),
        })),
    }
}

impl Screen for Laptop {
    fn update(&mut self, event: wire::ScreenEvent, ctx: &Ctx) -> Vec<wire::Effect> {
        use wire::pair_laptop_event::Kind as P;
        use wire::screen_event::Kind as E;
        if self.finished {
            return Vec::new();
        }
        match event.kind {
            Some(E::Appeared(_)) => self.assess(ctx),
            Some(E::PairLaptop(event)) => match event.kind {
                Some(P::Typed(typed)) => self.typed(ctx, typed.text),
                // `ScanTapped` is an intent: the shell reads a code, and the
                // machine moves only on what comes back.
                Some(P::Scan(_)) if self.waiting() => return Self::scan(ctx),
                Some(P::Primary(_)) => return self.primary(ctx),
                Some(P::Setup(_)) if self.waiting() => self.guide = true,
                Some(P::TypeInstead(_)) if self.waiting() => self.typing = true,
                Some(P::Mismatched(_)) => self.mismatch(ctx),
                Some(P::Secondary(_)) if self.guide && !self.from_backup => self.guide = false,
                Some(P::Secondary(_)) if self.phase == Phase::Pairing => self.stop(ctx),
                Some(P::Secondary(_)) if self.phase != Phase::Paired => self.finished = true,
                // `WordsTapped` IS AN INTENT: the words screen opens for a re-key
                // in this screen's place (in pairing's terms), so the pairing is
                // done. It is heard only where the door was drawn.
                Some(P::Words(_)) if self.phase == Phase::NeedsWords && self.rekey => {
                    self.finished = true;
                    return vec![wire::Effect {
                        kind: Some(wire::effect::Kind::OpenRoute(wire::OpenRoute {
                            route: Some(crate::custody::routes::rekey_for_pairing()),
                        })),
                    }];
                }
                _ => {}
            },
            Some(E::EffectResult(result)) => {
                if let Some(grants) = &mut self.grants {
                    let answers = match &result.outcome {
                        Some(wire::effect_result::Outcome::Secrets(batch)) => &batch.answers[..],
                        Some(wire::effect_result::Outcome::Failed(_)) => &[],
                        _ => return Vec::new(),
                    };
                    match grants.answered(&self.secrets, answers) {
                        secrets::GrantStep::Store(ops) => return vec![secrets::effect(ops)],
                        secrets::GrantStep::Ready(tokens) => {
                            if let Some(source) = &self.source {
                                door::pair(ctx, self.attempt, source, tokens);
                            }
                        }
                        secrets::GrantStep::Failed => {
                            self.phase = Phase::Failed;
                            self.notice = crate::strings::custody::keep_failed(ctx.locale());
                        }
                    }
                    self.grants = None;
                    return Vec::new();
                }
                match result.outcome {
                    Some(wire::effect_result::Outcome::CodeScanned(code)) => {
                        self.scanned(ctx, code.text);
                    }
                    // THE STORE'S ANSWER TO THE TOKEN WRITE: a refusal rolls the cache back.
                    Some(wire::effect_result::Outcome::Secrets(batched)) => {
                        let ops = std::mem::take(&mut self.writes);
                        self.secrets.absorb(&ops, &batched.answers);
                    }
                    _ => {}
                }
                // A scan the member backed out of, or the camera refused, is
                // nothing to say: the paste field is still there.
            }
            Some(E::OffThreadDone(done)) if done.tag == FORGET_TAG => {
                return self.forgot(ctx, &door::forgot(&done));
            }
            Some(E::OffThreadDone(done)) if done.tag == PAIR_TAG => {
                return self.answered(ctx, ctx.locale(), door::verdict(&done));
            }
            _ => {}
        }
        Vec::new()
    }

    fn closing(&mut self, core: &dyn centraid_core::screens::ScreenCtx) {
        if self.phase == Phase::Pairing {
            let _ = core.vault(door::stop(self.attempt));
        }
    }

    fn view(&self, ctx: &Ctx) -> wire::ViewState {
        wire::ViewState {
            kind: Some(wire::view_state::Kind::PairLaptop(self.state(ctx.locale()))),
            ..wire::ViewState::default()
        }
    }
}

impl Laptop {
    fn state(&self, locale: Locale) -> wire::PairLaptopState {
        let phase = self.phase;
        let title = match phase {
            Phase::Paired => words::paired_title(locale),
            Phase::Mismatch => words::mismatch_title(locale),
            // "Your words come first" only where words ARE the way out (the
            // re-key door); no vault keeps the screen's own title over its one
            // sentence.
            Phase::NeedsWords if self.rekey => words::needs_words_title(locale),
            _ => words::title(locale),
        };
        let barred = self.barred && phase == Phase::Failed;
        let entering = matches!(phase, Phase::Waiting | Phase::Failed) && !barred;
        // THE CODE FIELD IS OUT once asked for, and after any failure; a pairing leaves the page as it
        // was, so nothing jumps when it ends.
        let standing = entering || phase == Phase::Pairing;
        let field = standing && (self.typing || phase == Phase::Failed);
        let body = match phase {
            _ if field => words::ask_typed(locale),
            _ if standing => words::ask(locale),
            Phase::Paired => self
                .answer
                .as_ref()
                .map_or_else(String::new, |answer| paired_line(locale, answer)),
            _ => String::new(),
        };
        let primary = match phase {
            Phase::Waiting | Phase::Failed if !barred => {
                if field {
                    words::primary(locale)
                } else {
                    words::scan(locale)
                }
            }
            // A BARRED REFUSAL CLOSES: no retry would change the answer.
            Phase::Failed => shared::kit_done(locale),
            Phase::Paired => words::they_match(locale),
            Phase::NeedsWords => shared::kit_done(locale),
            Phase::Mismatch => shared::kit_retry(locale),
            _ => String::new(),
        };
        let accessibility_label = [title.as_str(), self.notice.as_str()]
            .iter()
            .filter(|part| !part.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join(". ");
        let paired = match (&phase, &self.answer) {
            (Phase::Paired, Some(answer)) => Some(answer),
            _ => None,
        };
        wire::PairLaptopState {
            joined: paired.map(|_| crate::room::blocks::courtyard(crate::room::blocks::ROOM_B, 0)),
            joined_device: paired.map_or_else(String::new, |answer| device_label(locale, answer)),
            phase: phase as i32,
            title,
            body,
            code_slots: if field { 8 } else { 0 },
            payload: if field {
                self.code.clone()
            } else {
                String::new()
            },
            payload_label: if field {
                words::paste_label(locale)
            } else {
                String::new()
            },
            payload_placeholder: if field {
                words::code_example(locale)
            } else {
                String::new()
            },
            // ONE SCAN, ON EVERY PHONE: the camera, which offers a photo too;
            // without one (the simulator), the photo picker.
            scan_label: if field && entering {
                words::scan(locale)
            } else {
                String::new()
            },
            type_label: if entering && !field {
                words::type_instead(locale)
            } else {
                String::new()
            },
            setup_label: if entering {
                words::setup_row(locale)
            } else {
                String::new()
            },
            guide: (self.guide && entering).then(|| super::guide(locale)),
            reject_label: if paired.is_some() {
                words::they_differ(locale)
            } else {
                String::new()
            },
            // THE WAY OUT OF NEEDS_WORDS: a vault that opened without its words
            // gets them back through re-key. A phone with no vault has no words
            // to enter, so no door.
            words_label: if phase == Phase::NeedsWords && self.rekey {
                words::words_action(locale)
            } else {
                String::new()
            },
            notice: self.notice.clone(),
            primary_enabled: if field && entering {
                code_of(&self.code).is_some()
            } else {
                !primary.is_empty() && !self.forgetting
            },
            primary_label: primary,
            secondary_label: if entering
                || phase == Phase::Mismatch
                || (phase == Phase::Pairing && !self.stopping)
            {
                shared::kit_cancel(locale)
            } else {
                String::new()
            },
            progress: if self.stopping {
                words::stopping(locale)
            } else if phase == Phase::Pairing {
                words::pairing(locale)
            } else if self.forgetting {
                words::forgetting(locale)
            } else {
                String::new()
            },
            safety_number: paired.map_or_else(String::new, |answer| answer.safety_number.clone()),
            accessibility_label,
            finished: self.finished,
            command: if standing {
                COMMAND.to_owned()
            } else {
                String::new()
            },
            safety_groups: paired.map_or_else(Vec::new, |answer| {
                answer
                    .safety_number
                    .split_whitespace()
                    .map(str::to_owned)
                    .collect()
            }),
            safety_label: if paired.is_some() {
                words::safety_label(locale)
            } else {
                String::new()
            },
            safety_hint: if paired.is_some() {
                words::safety_hint(locale)
            } else {
                String::new()
            },
        }
    }
}

/// The backup device's own name, or "your backup device" when it has none.
fn device_label(locale: Locale, answer: &Answer) -> String {
    if answer.label.trim().is_empty() {
        words::paired_who(locale)
    } else {
        answer.label.clone()
    }
}

/// **THE COMPARISON IS THE MEMBER'S** (#1029 §5, #1080 A7). A safety number a
/// member is shown but never asked to compare is decoration. The sentence says
/// what to do with it and what it means, and it says the second half plainly:
/// matching numbers mean nobody is in the middle.
fn paired_line(locale: Locale, answer: &Answer) -> String {
    let who = device_label(locale, answer);
    let place = if answer.address.trim().is_empty() {
        who.clone()
    } else {
        fill(
            &words::paired_at(locale),
            &[("who", &who), ("address", &answer.address)],
        )
    };
    fill(
        &words::paired_line(locale),
        &[("where", &place), ("who", &who)],
    )
}
