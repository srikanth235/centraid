//! THE CORE'S DOORS THE WORDS USE (#1135, lane H2): the phrase door (`phone.proto`'s
//! `PhraseRequest`: mint, judge, seed) and the restore request.
//!
//! This crate has no BIP39 (no word list, no checksum, no PBKDF2) and must not
//! grow one: a second implementation is a second opinion about which words are
//! a member's vaults. Minting, judging and seeding are one request kind on the
//! core and this module is the whole of what crosses. **`None` is "the core
//! could not be asked"**, never a verdict. The words and the seed never reach a
//! log line, an error or a `Debug`.

use std::fmt;

use centraid_api_proto::core_v1 as wire;
use centraid_core::screens::VaultRequest;
use prost::Message;

use super::secrets::{SEED_HEX_LENGTH, WORDS};
use crate::screen::Ctx;

fn phrase(ctx: &Ctx, op: wire::phrase_request::Op) -> Option<wire::PhraseResponse> {
    let request = VaultRequest::Phrase(wire::PhraseRequest { op: Some(op) });
    match ctx.vault(request).ok()?.kind? {
        wire::response::Kind::Phrase(answer) => Some(answer),
        _ => None,
    }
}

/// 24 words from the core's CSPRNG, or `None`.
#[must_use]
pub fn mint(ctx: &Ctx) -> Option<Vec<String>> {
    match phrase(ctx, wire::phrase_request::Op::Mint(wire::PhraseMint {}))?.answer? {
        wire::phrase_response::Answer::Minted(minted) if minted.words.len() == WORDS => {
            Some(minted.words)
        }
        _ => None,
    }
}

/// The seed (128 lowercase hex) the words make, or `None` when they are not a
/// phrase.
#[must_use]
pub fn seed(ctx: &Ctx, words: &[String]) -> Option<String> {
    let op = wire::phrase_request::Op::Seed(wire::PhraseSeed {
        words: words.to_vec(),
    });
    match phrase(ctx, op)?.answer? {
        wire::phrase_response::Answer::Seeded(seeded)
            if seeded.seed.len() == SEED_HEX_LENGTH / 2 =>
        {
            Some(to_hex(&seeded.seed))
        }
        _ => None,
    }
}

/// What the core said of the words as typed.
pub struct Verdict {
    pub cells: Vec<Cell>,
    pub verdict: Judged,
    /// 1-based; 0 for none.
    pub first_unknown: u32,
}

pub struct Cell {
    pub known: bool,
    pub suggestions: Vec<String>,
}

impl fmt::Debug for Verdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Verdict({:?}, first_unknown={}, <redacted>)",
            self.verdict, self.first_unknown
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Judged {
    Incomplete,
    UnknownWord,
    BadChecksum,
    Valid,
    TooMany,
}

/// What this phone already has for a key.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Here {
    /// Its vault is on this phone, so a restore replaces it.
    pub vault: bool,
    /// The device that vault is paired with; a restore reaches it without a code.
    pub device: Option<String>,
    /// That vault never had a backup device: its key opens no backup.
    pub never_paired: bool,
}

/// What this phone has for the words, or for the seed it holds.
#[must_use]
pub fn here(ctx: &Ctx, source: &Source) -> Here {
    let (words, seed) = match source {
        Source::Words(words) => (words.clone(), None),
        Source::Seed(seed) => (Vec::new(), from_hex(seed)),
    };
    let op = wire::phrase_request::Op::Here(wire::PhraseHere { words, seed });
    match phrase(ctx, op).and_then(|response| response.answer) {
        Some(wire::phrase_response::Answer::Found(found)) => Here {
            vault: found.vault,
            device: found.device.filter(|name| !name.is_empty()),
            never_paired: found.never_paired,
        },
        _ => Here::default(),
    }
}

/// Each cell and the phrase judged, or `None`.
#[must_use]
pub fn check(ctx: &Ctx, words: &[String]) -> Option<Verdict> {
    let op = wire::phrase_request::Op::Check(wire::PhraseCheck {
        words: words.to_vec(),
    });
    let wire::phrase_response::Answer::Checked(checked) = phrase(ctx, op)?.answer? else {
        return None;
    };
    use wire::phrase_checked::Verdict as V;
    Some(Verdict {
        cells: checked
            .words
            .iter()
            .map(|cell| Cell {
                known: cell.known,
                suggestions: cell.suggestions.clone(),
            })
            .collect(),
        verdict: match V::try_from(checked.verdict) {
            Ok(V::Valid) => Judged::Valid,
            Ok(V::UnknownWord) => Judged::UnknownWord,
            Ok(V::BadChecksum) => Judged::BadChecksum,
            Ok(V::TooMany) => Judged::TooMany,
            // UNSPECIFIED IS READ AS INCOMPLETE: a verdict this build has no
            // name for never opens the Restore button.
            _ => Judged::Incomplete,
        },
        first_unknown: checked.first_unknown,
    })
}

// ---------------------------------------------------------------------------
// Restore
// ---------------------------------------------------------------------------

/// WHY A RESTORE BROUGHT NOTHING BACK, by the core's code and never by its
/// logs-only detail. "No vault for these words" is not here: it is an answer
/// with no vaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestoreRefusal {
    /// `PAIRING_CODE_EXPIRED`, `INVALID_REQUEST`: the device no longer takes that code, or it is
    /// not one.
    WrongCode,
    /// `PAIRING_CODE_NOT_FOUND`: nothing answered to that code. It may be wrong, or this phone or
    /// the device may be offline: the core cannot tell which.
    CodeNotFound,
    /// `PEER_UNREACHABLE` and everything unrecognised: the gateway did not
    /// answer. The one refusal whose remedy, trying again, is never harmful.
    Unreachable,
    /// `UNAUTHORIZED`: the gateway answered and would not take this phone's
    /// claim on the vault.
    NotTaken,
    /// `INTERNAL`: what the gateway sent did not open, or failed its checks.
    /// Nothing was laid down and nothing was claimed, so the old phone still
    /// backs up (#1047 R3).
    DidNotCheck,
    /// `BACKUP_UNREADABLE`: no backup the device holds opens in this version (#1188, B2, B5).
    CantOpen,
    /// `BACKUP_FROM_NEWER_BUILD`: a newer Centraid made the backup; update, then restore.
    NewerBuild,
}

impl RestoreRefusal {
    /// The refusal a core error is.
    #[must_use]
    pub fn of(code: wire::ErrorCode) -> Self {
        match code {
            wire::ErrorCode::Internal => Self::DidNotCheck,
            wire::ErrorCode::BackupUnreadable => Self::CantOpen,
            wire::ErrorCode::BackupFromNewerBuild => Self::NewerBuild,
            wire::ErrorCode::Unauthorized => Self::NotTaken,
            wire::ErrorCode::PairingCodeNotFound => Self::CodeNotFound,
            wire::ErrorCode::PairingCodeExpired | wire::ErrorCode::InvalidRequest => {
                Self::WrongCode
            }
            _ => Self::Unreachable,
        }
    }
}

/// One vault a restore laid down.
#[derive(Clone, PartialEq, Eq)]
pub struct RestoredVaultAt {
    pub path: String,
    pub index: u32,
    pub rows: i64,
    pub safety_number: String,
    /// The entry it came back from when it is on its own words; `None` for the
    /// member's.
    pub own: Option<String>,
    /// How many of the thumbnails and previews its backup names came back with it, and how many
    /// it names. The rest are fetched on demand; both 0 when it names none.
    pub derivatives_landed: u32,
    pub derivatives_total: u32,
}

/// One vault a restore checked and could not claim. The core's `reason` is a
/// support-log string and is not carried: a member's sentence is never built
/// from logs-only detail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnclaimedVaultAt {
    pub index: u32,
    pub vault_id: String,
    pub own: Option<String>,
    /// The claim LANDED but keeping the vault on this phone failed: the old phone is already
    /// stopped and restoring again finishes it. False: the old phone is still the writer.
    pub claimed: bool,
    /// This phone's copy holds changes the backup does not, so nothing was asked of the device.
    pub newer_here: bool,
}

/// What a restore answered. `Debug` carries counts only: a path or a safety
/// number is not a log line's to keep.
#[derive(Clone, PartialEq, Default)]
pub struct RestoreAnswer {
    pub vaults: Vec<RestoredVaultAt>,
    pub gap_scanned: u32,
    pub unclaimed: Vec<UnclaimedVaultAt>,
    /// An older backup offered in place of a newest that will not open (#1188, B5). When set,
    /// nothing was restored or claimed.
    pub offers: Vec<OfferAt>,
    /// A newest backup the restore could not prove is the newest (#1191, E8). When set, nothing
    /// was restored or claimed; the member decides.
    pub unproven: Vec<UnprovenAt>,
    /// A vault whose copy on this phone holds changes no backup has, and that this restore would
    /// replace (#1301). When set, nothing was restored or claimed; the member decides.
    pub unsent: Vec<UnsentAt>,
    /// The vault in front, when this restore would remove it (#1301). When set, nothing was restored
    /// or claimed; the member decides, or is stopped.
    pub here: Option<Box<wire::VaultHere>>,
    /// The backup device the restore reached, as its pairing code names it.
    pub device: String,
    /// The tokens the restore's claims minted. The shell keeps them in the device store (#1191 E12);
    /// the core holds none on disk.
    pub tokens: Vec<MintedToken>,
    pub credentials_to_store: Vec<wire::GatewayToken>,
}

/// One token a claim minted, with the path of the vault file it belongs to. Never printed.
#[derive(Clone, PartialEq, Eq)]
pub struct MintedToken {
    pub path: String,
    pub vault_id: String,
    pub gateway_id: String,
    pub token: String,
}

/// The newest backup a restore could read for a vault, when it cannot prove it holds the newest.
#[derive(Clone, PartialEq, Default)]
pub struct UnprovenAt {
    pub consent: Option<wire::RestoreConsent>,
    pub index: u32,
    /// When it was taken, the backup device's record.
    pub taken_at_ms: i64,
    /// The backup device it is on.
    pub label: String,
    /// Records and files in bytes; 0 when it could not be read.
    pub bytes: u64,
    /// The other known devices that were silent (0) or hold a newer backup (when it was set).
    pub elsewhere: Vec<(String, i64)>,
    /// It replaces a vault on this phone.
    pub replaces: bool,
    /// It is another vault than the one in front, which it would remove.
    pub here: Option<Box<wire::VaultHere>>,
}

/// A vault this phone holds changes for that no backup has, and that the restore would replace.
#[derive(Clone, PartialEq, Eq)]
pub struct UnsentAt {
    pub consent: Option<wire::UnsentConsent>,
    pub index: u32,
    /// The items with changes, or `None` when the core cannot count them truthfully.
    pub items: Option<u64>,
    /// When the backup that would replace the copy was taken.
    pub taken_at_ms: i64,
    pub device: String,
}

/// One vault whose newest backup would not open and whose older one does.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct OfferAt {
    pub consent: Option<wire::RestoreConsent>,
    pub index: u32,
    pub newest_taken_at_ms: i64,
    pub offered_taken_at_ms: i64,
    /// The backup device, as its pairing code names it.
    pub device: String,
}

impl fmt::Debug for RestoreAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "RestoreAnswer(vaults={}, unclaimed={}, offers={}, unproven={}, unsent={}, here={}, gap_scanned={})",
            self.vaults.len(),
            self.unclaimed.len(),
            self.offers.len(),
            self.unproven.len(),
            self.unsent.len(),
            self.here.is_some(),
            self.gap_scanned
        )
    }
}

impl fmt::Debug for RestoredVaultAt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "RestoredVaultAt(index={}, rows={})",
            self.index, self.rows
        )
    }
}

impl RestoreAnswer {
    /// This answer's vaults, marked as entry `id`'s.
    #[must_use]
    pub fn tagged_own(&self, id: &str) -> Self {
        Self {
            vaults: self
                .vaults
                .iter()
                .map(|vault| RestoredVaultAt {
                    own: Some(id.to_owned()),
                    ..vault.clone()
                })
                .collect(),
            gap_scanned: self.gap_scanned,
            unclaimed: self
                .unclaimed
                .iter()
                .map(|vault| UnclaimedVaultAt {
                    own: Some(id.to_owned()),
                    ..vault.clone()
                })
                .collect(),
            offers: self.offers.clone(),
            unproven: self.unproven.clone(),
            unsent: self.unsent.clone(),
            here: self.here.clone(),
            device: self.device.clone(),
            tokens: self.tokens.clone(),
            credentials_to_store: self.credentials_to_store.clone(),
        }
    }

    /// One answer out of several.
    #[must_use]
    pub fn merged(mut answers: Vec<Self>) -> Self {
        if answers.len() == 1 {
            return answers.remove(0);
        }
        Self {
            vaults: answers.iter().flat_map(|a| a.vaults.clone()).collect(),
            gap_scanned: answers.iter().map(|a| a.gap_scanned).sum(),
            unclaimed: answers.iter().flat_map(|a| a.unclaimed.clone()).collect(),
            offers: answers.iter().flat_map(|a| a.offers.clone()).collect(),
            unproven: answers.iter().flat_map(|a| a.unproven.clone()).collect(),
            unsent: answers.iter().flat_map(|a| a.unsent.clone()).collect(),
            here: answers.iter().find_map(|a| a.here.clone()),
            device: answers
                .iter()
                .map(|a| a.device.clone())
                .find(|device| !device.is_empty())
                .unwrap_or_default(),
            tokens: answers.iter().flat_map(|a| a.tokens.clone()).collect(),
            credentials_to_store: answers
                .iter()
                .flat_map(|a| a.credentials_to_store.clone())
                .collect(),
        }
    }
}

/// What a restore asks with: the words (as typed) or the seed this phone holds.
/// **Redacted.**
#[derive(Clone)]
pub enum Source {
    Words(Vec<String>),
    Seed(String),
}

impl fmt::Debug for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Source(<redacted>)")
    }
}

/// The wire request for `source`, against the gateway `payload` names (the
/// pairing text its `pair` verb printed). `None` when a seed is not a seed.
#[must_use]
pub fn restore_request(source: &Source, payload: &str) -> Option<wire::RestoreRequest> {
    Some(match source {
        // THE WORDS AS ONE STRING, because `RecoveryPhrase::parse` owns what a
        // phrase is and a second parser here would disagree with it.
        Source::Words(words) => wire::RestoreRequest {
            phrase: words.join(" "),
            payload: payload.to_owned(),
            ..wire::RestoreRequest::default()
        },
        // `phrase` is left empty: the core refuses a request carrying both.
        Source::Seed(seed) => wire::RestoreRequest {
            seed: Some(from_hex(seed)?),
            payload: payload.to_owned(),
            ..wire::RestoreRequest::default()
        },
    })
}

/// The answer a restore response is.
#[must_use]
pub fn restore_answer(response: &wire::RestoreResponse) -> RestoreAnswer {
    let here = response.vault_here.clone().map(Box::new);
    RestoreAnswer {
        credentials_to_store: response.credentials_to_store.clone(),
        device: response.device.clone(),
        vaults: response
            .vaults
            .iter()
            .map(|vault| RestoredVaultAt {
                path: vault.path.clone(),
                index: vault.index,
                rows: vault.rows,
                safety_number: vault.safety_number.clone(),
                own: None,
                derivatives_landed: vault.derivatives_landed,
                derivatives_total: vault.derivatives_total,
            })
            .collect(),
        gap_scanned: response.gap_scanned,
        tokens: response
            .tokens
            .iter()
            .filter_map(|token| {
                let vault = response
                    .vaults
                    .iter()
                    .find(|vault| vault.vault_id == token.vault_id)?;
                Some(MintedToken {
                    path: vault.path.clone(),
                    vault_id: token.vault_id.clone(),
                    gateway_id: token.gateway_id.clone(),
                    token: token.token.clone(),
                })
            })
            .collect(),
        offers: response
            .older_offers
            .iter()
            .map(|offer| OfferAt {
                consent: offer.consent.clone(),
                index: offer.index,
                newest_taken_at_ms: offer.newest_taken_at_ms,
                offered_taken_at_ms: offer.offered_taken_at_ms,
                device: offer.device.clone(),
            })
            .collect(),
        unproven: response
            .unproven_newest
            .iter()
            .map(|newest| UnprovenAt {
                consent: newest.consent.clone(),
                index: newest.index,
                taken_at_ms: newest.taken_at_ms,
                label: newest.label.clone(),
                bytes: newest.bytes,
                elsewhere: newest
                    .elsewhere
                    .iter()
                    .map(|other| (other.name.clone(), other.newer_ms))
                    .collect(),
                replaces: newest.replaces,
                here: here.clone(),
            })
            .collect(),
        here: here.clone(),
        unsent: response
            .unsent_local
            .iter()
            .map(|local| UnsentAt {
                consent: local.consent.clone(),
                index: local.index,
                items: local.items,
                taken_at_ms: local.taken_at_ms,
                device: response.device.clone(),
            })
            .collect(),
        // A VAULT THAT STAYED WITH THE OLD PHONE (R-1047-R5), by index and id.
        unclaimed: response
            .unclaimed
            .iter()
            .map(|vault| UnclaimedVaultAt {
                index: vault.index,
                vault_id: vault.vault_id.clone(),
                own: None,
                claimed: vault.claimed,
                newer_here: vault.newer_here,
            })
            .collect(),
    }
}

/// The tag a restore's off-thread answer comes back under.
pub const RESTORE: &str = "restore";

/// Send a restore. It waits on a gateway, so it runs off the runtime's lock
/// ([`Ctx::vault_async`]) and answers the asking screen as
/// [`wire::OffThreadDone`] under [`RESTORE`]; [`restored`] reads it.
pub fn send_restore(ctx: &Ctx, request: wire::RestoreRequest) {
    ctx.vault_async(RESTORE, VaultRequest::Restore(request));
}

/// What a restore's [`wire::OffThreadDone`] carried.
pub fn restored(done: &wire::OffThreadDone) -> Result<RestoreAnswer, RestoreRefusal> {
    let Ok(called) = wire::VaultCalled::decode(done.bytes.as_slice()) else {
        return Err(RestoreRefusal::Unreachable);
    };
    // THE CODE SAYS WHICH REFUSAL (#1047 R3); the detail stays in the logs.
    if let Some(error) = called.error {
        return Err(RestoreRefusal::of(error.code()));
    }
    match wire::Response::decode(called.response.as_slice())
        .ok()
        .and_then(|response| response.kind)
    {
        Some(wire::response::Kind::Restore(response)) => Ok(restore_answer(&response)),
        // AN ANSWER WITH NO RESTORE ON IT is read as silence.
        _ => Err(RestoreRefusal::Unreachable),
    }
}

// ---------------------------------------------------------------------------
// Hex
// ---------------------------------------------------------------------------

#[must_use]
pub fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The 64-byte seed from its 128 hex characters, or `None`: a value read off a
/// screen is mistyped, and a malformed one is a refusal and not a crash.
#[must_use]
pub fn from_hex(text: &str) -> Option<Vec<u8>> {
    let hex: Vec<u8> = text
        .trim()
        .to_ascii_lowercase()
        .bytes()
        .filter(|b| *b != b' ' && *b != b'-')
        .collect();
    if hex.len() != SEED_HEX_LENGTH || !hex.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    hex.chunks(2)
        .map(|pair| {
            let high = (pair[0] as char).to_digit(16)?;
            let low = (pair[1] as char).to_digit(16)?;
            u8::try_from(high * 16 + low).ok()
        })
        .collect()
}
