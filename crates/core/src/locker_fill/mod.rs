//! FILLING IN OTHER APPS (#1301): one ask from the phone's fill service at a time, from the owner check
//! to the one answer. The words and pages are the rooms'; this is what they stand on.
//!
//! Nothing in Locker is read before [`Desk::open`], which each ask needs for itself: an open Locker
//! does not open this, and this does not open Locker. The key is held from there to the answer, and
//! goes with the ask when the page closes, the app leaves the screen or another ask starts.
//!
//! The iPhone's fill extension runs the same desk over a sealed copy and never opens the vault: [`copy`]
//! is what it holds, and [`keeper`] is how the app keeps it true.

pub mod backup;
pub mod browsers;
mod change;
pub mod copy;
pub mod keeper;
pub(crate) mod passkey;
mod source;

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError};

use centraid_api_proto::core_v1 as wire;
use centraid_vault::commands::locker::addresses::{self, Address};
use centraid_vault::commands::locker::reads::{LoginRef, PasskeyRef};
use centraid_vault::custody::locker_key;
use centraid_vault::file::fill_copy::{CopyVersion, FillKey};
use zeroize::Zeroizing;

use crate::error::{CoreError, Result};
use crate::handle::{Handle, LOCKER_IDLE_MS};
use backup::Backup;
use change::{Change, NewItem, NewPasskey, Secret};
use source::{Opened, Source};

/// The key of every room the desk names, before its id.
pub const ROOM: &str = "fill/";

const MOST_NAME: usize = 200;
const MOST_HANDLE_BYTES: usize = 64;
const HASH_BYTES: usize = 32;

/// Where the member is. The address is `None` when what the phone gave does not read as one, and then
/// nothing matches.
#[derive(Debug, Clone)]
pub struct Place {
    address: Option<Address>,
    app_name: String,
}

impl Place {
    #[must_use]
    pub fn of(place: Option<&wire::LockerFillPlace>) -> Self {
        let place = place.cloned().unwrap_or_default();
        let page = !place.address.is_empty()
            && (place.app.is_empty() || browsers::trusts(&place.app, &place.signers));
        if page {
            Self {
                address: Address::parse(&place.address).filter(|address| !address.is_app()),
                app_name: String::new(),
            }
        } else {
            Self {
                address: Address::app(&place.app, &place.signers),
                app_name: clean(&place.app_name),
            }
        }
    }

    #[must_use]
    pub fn is_app(&self) -> bool {
        self.address.as_ref().is_some_and(Address::is_app)
    }

    /// The address as it is registered, or empty when it does not read as one.
    #[must_use]
    pub fn shown(&self) -> String {
        self.address
            .as_ref()
            .map(Address::shown)
            .unwrap_or_default()
    }

    /// What a new login kept for it is called.
    #[must_use]
    pub fn name(&self) -> String {
        if self.app_name.is_empty() {
            self.address.as_ref().map(Address::name).unwrap_or_default()
        } else {
            self.app_name.clone()
        }
    }
}

/// Text another app chose, as it may be drawn: one line, no marks that reorder it, and not long.
fn clean(text: &str) -> String {
    let line: String = text
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
        })
        .take(MOST_NAME)
        .collect();
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Which boxes the page has.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Boxes {
    pub username: bool,
    pub password: bool,
    pub code: bool,
}

impl Boxes {
    #[must_use]
    pub fn of(boxes: &[i32]) -> Self {
        use wire::LockerFillBox as B;
        let has = |one: B| boxes.contains(&(one as i32));
        Self {
            username: has(B::Username),
            password: has(B::Password),
            code: has(B::Code),
        }
    }

    #[must_use]
    pub const fn any(self) -> bool {
        self.username || self.password || self.code
    }

    const fn suits(self, login: &LoginRef) -> bool {
        (self.password && login.has_password)
            || (self.code && login.has_code)
            || (self.username && login.username.is_some())
    }
}

/// What the member lets Locker fill in other apps. Everything until they say otherwise; nothing when
/// what they said cannot be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Allowed {
    pub logins: bool,
    pub codes: bool,
    pub passkeys: bool,
}

pub const ALLOWED_KEY: &str = "settings.locker-fill";

impl Default for Allowed {
    fn default() -> Self {
        Self {
            logins: true,
            codes: true,
            passkeys: true,
        }
    }
}

impl Allowed {
    pub(crate) const NOTHING: Self = Self {
        logins: false,
        codes: false,
        passkeys: false,
    };

    fn of(kept: Option<&str>) -> Self {
        kept.map_or_else(Self::default, |kept| {
            serde_json::from_str(kept).unwrap_or(Self::NOTHING)
        })
    }

    /// The answers as the copy says them outside its seal. It has none for codes: see [`Desk::fills_codes`].
    fn said(self) -> u8 {
        u8::from(self.logins) | u8::from(self.passkeys) << 1
    }

    const fn heard(said: u8) -> Self {
        Self {
            logins: said & 1 != 0,
            codes: false,
            passkeys: said & 2 != 0,
        }
    }

    #[must_use]
    pub fn kept(self) -> String {
        serde_json::json!({
            "v": 1, "logins": self.logins, "codes": self.codes, "passkeys": self.passkeys,
        })
        .to_string()
    }

    /// The boxes that may be filled, of those a page has.
    #[must_use]
    pub const fn of_boxes(self, boxes: Boxes) -> Boxes {
        Boxes {
            username: boxes.username && self.logins,
            password: boxes.password && self.logins,
            code: boxes.code && self.codes,
        }
    }
}

/// What a site signs: the hash the phone gives, or what the client data is written from.
enum Client {
    Hash([u8; HASH_BYTES]),
    Asked { challenge: Vec<u8>, origin: String },
}

impl Client {
    /// The hash that is signed, and the client data when it was written here.
    fn settle(&self, ceremony: passkey::Ceremony) -> ([u8; HASH_BYTES], Vec<u8>) {
        match self {
            Self::Hash(hash) => (*hash, Vec::new()),
            Self::Asked { challenge, origin } => {
                let written = passkey::client_data_json(ceremony, challenge, origin);
                (passkey::hash_of(&written), written)
            }
        }
    }
}

struct PasskeyNew {
    client: Client,
    site: String,
    site_name: String,
    user_handle: Vec<u8>,
    user_name: String,
    display_name: String,
    exclude: BTreeSet<String>,
}

struct PasskeyUse {
    client: Client,
    site: String,
    allow: BTreeSet<String>,
    password_too: bool,
}

enum Ask {
    Fill {
        boxes: Boxes,
        all: bool,
    },
    Save {
        username: String,
        password: Zeroizing<String>,
    },
    PasskeyNew(PasskeyNew),
    PasskeyUse(PasskeyUse),
}

struct Session {
    id: String,
    place: Place,
    ask: Ask,
    copy: Option<CopyVersion>,
    key: Option<FillKey>,
    opened: Option<Arc<dyn Opened>>,
    touched_ms: i64,
}

/// The one ask in hand.
#[derive(Default)]
pub(crate) struct Slot(Mutex<Option<Session>>);

impl Slot {
    pub(crate) fn clear(&self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// A new ask cannot read the old switches and arrive after a revocation.
    fn write_settings(&self, allowed: Allowed, save: impl FnOnce() -> Result<()>) -> Result<()> {
        let mut slot = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        save()?;
        if slot.as_ref().is_some_and(|session| match &session.ask {
            Ask::Fill { boxes, .. } => allowed.of_boxes(*boxes) != *boxes,
            Ask::Save { .. } => !allowed.logins,
            Ask::PasskeyNew(_) => !allowed.passkeys,
            Ask::PasskeyUse(ask) => !allowed.passkeys || ask.password_too && !allowed.logins,
        }) {
            *slot = None;
        }
        Ok(())
    }
}

/// Why an ask cannot go on. None carries a value or an item's name.
#[derive(Debug, thiserror::Error)]
pub enum Refusal {
    /// The page was closed, or another took its place.
    #[error("this fill ended")]
    Ended,
    /// The owner has not been checked for this ask.
    #[error("the owner was not checked for this fill")]
    Closed,
    /// There is no copy to fill from that can be read: the app has to write one.
    #[error("what is filled from is not ready")]
    NotReady,
    /// The item or passkey is gone.
    #[error("the item is no longer in Locker")]
    Gone,
    /// The sealed value does not open under this vault's key.
    #[error("a sealed value cannot be opened")]
    Damaged,
    /// The item has nothing for the boxes the page has.
    #[error("the item has nothing for these boxes")]
    Nothing,
    #[error(transparent)]
    Core(#[from] CoreError),
}

impl From<centraid_vault::VaultError> for Refusal {
    fn from(error: centraid_vault::VaultError) -> Self {
        Self::Core(error.into())
    }
}

impl From<locker_key::LockerKeyError> for Refusal {
    fn from(error: locker_key::LockerKeyError) -> Self {
        match error {
            locker_key::LockerKeyError::Sqlite(error) => {
                Self::Core(centraid_vault::VaultError::from(error).into())
            }
            _ => Self::Damaged,
        }
    }
}

type Answer<T> = std::result::Result<T, Refusal>;

/// What a room may draw of the ask without reading Locker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum About {
    Fill {
        boxes: Boxes,
        all: bool,
    },
    Save {
        username: String,
    },
    PasskeyNew {
        site: String,
        site_name: String,
        user_name: String,
        /// See [`Made::BackUpFirst`]. `None` on a phone where a passkey may say that it is not backed up.
        backup: Option<Backup>,
    },
    PasskeyUse {
        site: String,
        password_too: bool,
    },
}

#[derive(Debug, Clone)]
pub struct View {
    pub place: Place,
    pub about: About,
    /// Whether the owner was checked for this ask.
    pub opened: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Login {
    pub item_id: String,
    pub title: String,
    pub account: String,
    /// Where it is kept for, as it is registered; empty when it has no address that reads as one.
    pub address: String,
}

impl Login {
    fn of(login: &LoginRef) -> Self {
        Self {
            item_id: login.item_id.clone(),
            title: login.title.clone(),
            account: login.username.clone().unwrap_or_default(),
            address: login
                .address
                .as_deref()
                .and_then(Address::parse)
                .map(|address| address.shown())
                .unwrap_or_default(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Logins {
    /// Kept for this address.
    pub here: Vec<Login>,
    pub others: Vec<Login>,
}

pub enum Filled {
    Ready(wire::ShellFillLogin),
    /// It is kept for another address: the member is asked, with both named, before anything is given.
    AskFirst(Login),
}

/// What the member chose for a login they just used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Keep {
    /// Whatever is right, asking when an item would change.
    Decide,
    AsNew,
    Over(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kept {
    Saved,
    /// Locker holds this login already.
    Already,
    /// These are for this address with another password. None is changed until one is chosen.
    Choose(Vec<Login>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Passkey {
    pub passkey_id: String,
    pub account: String,
    pub last_used_at: Option<String>,
}

pub enum Made {
    Ready(wire::ShellPasskeyMade),
    /// The site named a passkey that is kept here already.
    Already,
    /// This phone's system takes only a passkey that says it is backed up, and it would not be.
    BackUpFirst(Backup),
}

/// Whether there is anything to fill from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    Ready,
    /// The app has to write the copy first.
    NotReady,
}

/// The fill desk of the vault in front, or of its copy.
#[derive(Clone)]
pub struct Desk(Arc<dyn Source>);

impl Desk {
    pub(crate) fn of(front: Handle) -> Self {
        Self(Arc::new(source::InVault(front)))
    }

    #[must_use]
    pub fn over(copy: Arc<copy::InCopy>) -> Self {
        Self(copy)
    }

    #[must_use]
    pub fn allowed(&self) -> Allowed {
        self.0.settings().0
    }

    /// Whether this phone can fill one-time codes. One that fills through the copy cannot: iOS offers codes
    /// only from a list the app registers with it, and Locker registers nothing.
    #[must_use]
    pub fn fills_codes(&self) -> bool {
        self.0.fills_codes()
    }

    #[must_use]
    pub fn standing(&self) -> Standing {
        self.0.standing()
    }

    /// Take an ask, ending the one in hand, and answer its id. `None` when the member turned this
    /// off, or the page has no box to fill.
    ///
    /// # Errors
    /// An ask that is not complete, or a passkey for a site its address does not match.
    pub fn start(&self, ask: &wire::locker_fill_request::Kind) -> Result<Option<String>> {
        use wire::locker_fill_request::Kind as K;
        let touched_ms = self.0.now_ms();
        let mut slot = self
            .0
            .slot()
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *slot = None;
        let (allowed, copy) = self.0.settings();
        let (place, ask) = match ask {
            K::Fill(ask) => {
                let boxes = allowed.of_boxes(Boxes::of(&ask.boxes));
                if !boxes.any() {
                    return Ok(None);
                }
                (
                    Place::of(ask.place.as_ref()),
                    Ask::Fill {
                        boxes,
                        all: ask.all,
                    },
                )
            }
            K::Save(_) if !allowed.logins => return Ok(None),
            K::PasskeyNew(_) | K::PasskeyUse(_) if !allowed.passkeys => return Ok(None),
            K::Save(ask) => {
                let place = Place::of(ask.place.as_ref());
                if place.address.is_none() || ask.password.is_empty() {
                    return Err(incomplete("a login to keep has an address and a password"));
                }
                (
                    place,
                    Ask::Save {
                        username: ask.username.trim().to_owned(),
                        password: Zeroizing::new(ask.password.clone()),
                    },
                )
            }
            K::PasskeyNew(ask) => passkey_new(ask)?,
            K::PasskeyUse(ask) => {
                let (place, mut ask) = passkey_use(ask)?;
                ask.password_too &= allowed.logins;
                (place, Ask::PasskeyUse(ask))
            }
            K::End(_) | K::Offered(_) | K::Browsers(_) | K::Copy(_) => {
                return Err(incomplete("this request starts no fill"));
            }
        };
        let id = new_id();
        *slot = Some(Session {
            id: id.clone(),
            place,
            ask,
            copy,
            key: None,
            opened: None,
            touched_ms,
        });
        Ok(Some(id))
    }

    /// Drop the ask `id` with its key and what it carried.
    pub fn end(&self, id: &str) {
        let _ = self.finish(id);
    }

    fn finish(&self, id: &str) -> Answer<()> {
        let mut slot = self.slot();
        if slot.as_ref().is_none_or(|session| session.id != id) {
            return Err(Refusal::Ended);
        }
        *slot = None;
        Ok(())
    }

    pub fn end_any(&self) {
        self.0.slot().clear();
    }

    /// How long the ask in hand may still sit untouched, 0 when there is none.
    #[must_use]
    pub fn closes_in_ms(&self) -> u64 {
        self.slot().as_ref().map_or(0, |session| {
            session.left_ms(self.0.now_ms()).try_into().unwrap_or(0)
        })
    }

    /// The member did something on the page of the ask in hand, so it stays open as an open Locker
    /// does.
    pub fn touch(&self) {
        if let Some(session) = self.slot().as_mut() {
            session.touched_ms = self.0.now_ms();
        }
    }

    #[must_use]
    pub fn view(&self, id: &str) -> Option<View> {
        self.with(id, |session| {
            Ok(View {
                place: session.place.clone(),
                about: match &session.ask {
                    Ask::Fill { boxes, all } => About::Fill {
                        boxes: *boxes,
                        all: *all,
                    },
                    Ask::Save { username, .. } => About::Save {
                        username: username.clone(),
                    },
                    Ask::PasskeyNew(ask) => About::PasskeyNew {
                        site: ask.site.clone(),
                        site_name: ask.site_name.clone(),
                        user_name: ask.user_name.clone(),
                        backup: self.0.backup(),
                    },
                    Ask::PasskeyUse(ask) => About::PasskeyUse {
                        site: ask.site.clone(),
                        password_too: ask.password_too,
                    },
                },
                opened: session.opened.is_some(),
            })
        })
        .ok()
    }

    /// The password of a login to keep, for the member to look at: it came with the ask.
    ///
    /// # Errors
    /// The ask ended or is another kind.
    pub fn password_to_keep(&self, id: &str) -> Answer<Zeroizing<String>> {
        self.with(id, |session| match &session.ask {
            Ask::Save { password, .. } => Ok(password.clone()),
            _ => Err(Refusal::Ended),
        })
    }

    /// The phone's owner check passed for this ask.
    ///
    /// # Errors
    /// The ask ended, this vault's keys are not here, or the copy cannot be read.
    pub fn open(&self, id: &str) -> Answer<()> {
        let permit = {
            let mut slot = self.slot();
            let session = slot
                .as_mut()
                .filter(|session| session.id == id)
                .ok_or(Refusal::Ended)?;
            session.copy.zip(session.key.take())
        };
        let opened = self.0.open(permit)?;
        let mut slot = self.slot();
        let session = slot
            .as_mut()
            .filter(|session| session.id == id)
            .ok_or(Refusal::Ended)?;
        session.opened = Some(opened);
        session.touched_ms = self.0.now_ms();
        Ok(())
    }

    /// The phone did not know the member. Counted where a refused unlock of Locker is.
    ///
    /// # Errors
    /// The ask ended, or the count could not be written.
    pub fn refused(&self, id: &str) -> Answer<u32> {
        self.with(id, |_| Ok(()))?;
        let at = centraid_vault::clock::format_iso_ms(self.0.now_ms());
        self.0.refused(&at)
    }

    /// How often the phone did not know the member since Locker was last opened, and when last.
    ///
    /// # Errors
    /// The count cannot be read.
    pub fn refusals(&self) -> Result<(u32, Option<String>)> {
        self.0.refusals()
    }

    /// The logins with something for the boxes the page has, those kept for its address apart.
    ///
    /// # Errors
    /// The ask ended or is not open.
    pub fn logins(&self, id: &str) -> Answer<Logins> {
        let (opened, place, boxes) = self.with(id, |session| {
            Ok((session.opened()?, session.place.clone(), session.boxes()?))
        })?;
        let mut found = Logins::default();
        let here = here(&*opened, &place)?;
        for login in opened.logins()? {
            if boxes.suits(&login) {
                let list = if here.contains(&login.item_id) {
                    &mut found.here
                } else {
                    &mut found.others
                };
                list.push(Login::of(&login));
            }
        }
        for list in [&mut found.here, &mut found.others] {
            list.sort_by_cached_key(|login| {
                (
                    login.title.to_lowercase(),
                    login.account.to_lowercase(),
                    login.item_id.clone(),
                )
            });
        }
        self.with(id, |_| Ok(found))
    }

    /// Give the page a login. One kept for another address is given only once `agreed`.
    ///
    /// # Errors
    /// The ask ended or is not open, or the item cannot fill these boxes.
    pub fn fill(&self, id: &str, item_id: &str, agreed: bool) -> Answer<Filled> {
        let logins = self.logins(id)?;
        let found = |list: &[Login]| list.iter().find(|login| login.item_id == item_id).cloned();
        let login = if let Some(login) = found(&logins.here) {
            login
        } else {
            let login = found(&logins.others).ok_or(Refusal::Gone)?;
            if !agreed {
                return Ok(Filled::AskFirst(login));
            }
            login
        };
        let (opened, boxes) = self.with(id, |session| Ok((session.opened()?, session.boxes()?)))?;
        let mut answer = wire::ShellFillLogin::default();
        if boxes.username {
            answer.username = login.account;
        }
        if boxes.password
            && let Some(password) = opened.password(item_id)?
        {
            answer.password = password.to_string();
        }
        if boxes.code
            && let Some(seed) = opened.code_seed(item_id)?
        {
            answer.code = crate::locker_totp::code_at(&seed, self.0.now_ms())
                .ok_or(Refusal::Damaged)?
                .code;
        }
        if answer == wire::ShellFillLogin::default() {
            return Err(Refusal::Nothing);
        }
        self.finish(id)?;
        self.used(&*opened, item_id, None);
        Ok(Filled::Ready(answer))
    }

    /// Keep the login the member just used, or say what stands in the way.
    ///
    /// # Errors
    /// The ask ended or is not open, or it could not be kept. Nothing is changed then.
    pub fn save(&self, id: &str, how: &Keep) -> Answer<Kept> {
        let (opened, place, username, password) = self.with(id, |session| match &session.ask {
            Ask::Save { username, password } => Ok((
                session.opened()?,
                session.place.clone(),
                username.clone(),
                password.clone(),
            )),
            _ => Err(Refusal::Ended),
        })?;
        let here = here(&*opened, &place)?;
        let mut logins = opened.logins()?;
        logins.retain(|login| here.contains(&login.item_id));
        let same_account = |login: &LoginRef| {
            username.is_empty()
                || login
                    .username
                    .as_deref()
                    .is_some_and(|kept| kept.trim().to_lowercase() == username.to_lowercase())
        };
        logins.retain(same_account);
        let change = match how {
            Keep::Decide => {
                for login in &logins {
                    if opened
                        .password(&login.item_id)?
                        .is_some_and(|kept| *kept == *password)
                    {
                        self.finish(id)?;
                        self.used(&*opened, &login.item_id, None);
                        return Ok(Kept::Already);
                    }
                }
                if !logins.is_empty() {
                    let choices = logins.iter().map(Login::of).collect();
                    return self.with(id, |_| Ok(Kept::Choose(choices)));
                }
                Change::Login {
                    item: new_item(&place, &username, Some(&password)),
                }
            }
            Keep::AsNew => Change::Login {
                item: new_item(&place, &username, Some(&password)),
            },
            Keep::Over(item_id) => {
                let login = logins
                    .iter()
                    .find(|login| login.item_id == *item_id)
                    .ok_or(Refusal::Gone)?;
                Change::Password {
                    item_id: item_id.clone(),
                    rev: opened.version(item_id)?,
                    password: Secret::of(&password),
                    otherwise: new_item(
                        &place,
                        login.username.as_deref().unwrap_or(&username),
                        Some(&password),
                    ),
                }
            }
        };
        self.keep(id, change)?;
        Ok(Kept::Saved)
    }

    /// The passkeys the site takes, the one used or made last first: a site that gives an account a second
    /// one may have dropped the first.
    ///
    /// # Errors
    /// The ask ended or is not open.
    pub fn passkeys(&self, id: &str) -> Answer<Vec<Passkey>> {
        Ok(self
            .usable(id)?
            .1
            .into_iter()
            .map(|passkey| Passkey {
                account: account_of(&passkey),
                passkey_id: passkey.passkey_id,
                last_used_at: passkey.last_used_at,
            })
            .collect())
    }

    /// Make the passkey, keep it, and only then answer the site.
    ///
    /// # Errors
    /// The ask ended or is not open, or it could not be kept: the site is told nothing then.
    pub fn make_passkey(&self, id: &str) -> Answer<Made> {
        let (opened, place, site) = self.with(id, |session| match &session.ask {
            Ask::PasskeyNew(ask) => {
                Ok((session.opened()?, session.place.clone(), ask.site.clone()))
            }
            _ => Err(Refusal::Ended),
        })?;
        let held = opened.passkeys(&site)?;
        let excluded = self.with_new(id, |ask| {
            Ok(held.iter().any(|passkey| {
                passkey
                    .credential_id
                    .as_ref()
                    .is_some_and(|credential| ask.exclude.contains(credential))
            }))
        })?;
        if excluded {
            self.finish(id)?;
            return Ok(Made::Already);
        }
        let backup = self.0.backup();
        if let Some(standing) = backup.filter(|standing| !standing.works()) {
            return Ok(Made::BackUpFirst(standing));
        }
        let account = self.with_new(id, |ask| Ok(ask.user_name.clone()))?;
        let here = here(&*opened, &place)?;
        let mut onto = opened.logins()?;
        onto.retain(|login| {
            here.contains(&login.item_id)
                && !account.is_empty()
                && login
                    .username
                    .as_deref()
                    .is_some_and(|kept| kept.trim().to_lowercase() == account.to_lowercase())
        });
        let made = passkey::make(&site, backup.is_some()).map_err(|_| Refusal::Damaged)?;
        let mut otherwise = new_item(&place, &account, None);
        let (passkey, client_data_json) = self.with_new(id, |ask| {
            if !ask.site_name.is_empty() {
                otherwise.title.clone_from(&ask.site_name);
            }
            Ok((
                NewPasskey {
                    passkey_id: new_id(),
                    site: ask.site.clone(),
                    site_name: ask.site_name.clone(),
                    user_handle: passkey::encode(&ask.user_handle),
                    user_name: ask.user_name.clone(),
                    display_name: ask.display_name.clone(),
                    credential_id: passkey::encode(&made.credential_id),
                    algorithm: passkey::ALGORITHM.to_owned(),
                    key: Secret::of(&made.secret),
                },
                ask.client.settle(passkey::Ceremony::Create).1,
            ))
        })?;
        self.keep(
            id,
            Change::Passkey {
                onto: match onto.as_slice() {
                    [one] => Some(one.item_id.clone()),
                    _ => None,
                },
                otherwise,
                passkey,
            },
        )?;
        Ok(Made::Ready(wire::ShellPasskeyMade {
            credential_id: made.credential_id,
            attestation_object: made.attestation_object,
            authenticator_data: made.authenticator_data,
            public_key: made.public_key,
            algorithm: passkey::ES256,
            client_data_json,
        }))
    }

    /// Sign in with a passkey.
    ///
    /// # Errors
    /// The ask ended or is not open, or the passkey is gone or damaged.
    pub fn sign_in(&self, id: &str, passkey_id: &str) -> Answer<wire::ShellPasskeySigned> {
        let (opened, usable) = self.usable(id)?;
        let chosen = usable
            .into_iter()
            .find(|passkey| passkey.passkey_id == passkey_id)
            .ok_or(Refusal::Gone)?;
        let secret = opened.passkey_key(&chosen)?;
        let backed_up = opened.backed_up(&chosen);
        let signed = self.with(id, |session| {
            let Ask::PasskeyUse(ask) = &session.ask else {
                return Err(Refusal::Ended);
            };
            let (hash, client_data_json) = ask.client.settle(passkey::Ceremony::Get);
            let signed = passkey::sign(&ask.site, &secret, backed_up, &hash)
                .map_err(|_| Refusal::Damaged)?;
            Ok(wire::ShellPasskeySigned {
                credential_id: chosen
                    .credential_id
                    .as_deref()
                    .and_then(passkey::decode)
                    .ok_or(Refusal::Damaged)?,
                authenticator_data: signed.authenticator_data,
                signature: signed.signature,
                user_handle: chosen
                    .user_handle
                    .as_deref()
                    .and_then(passkey::decode)
                    .unwrap_or_default(),
                client_data_json,
            })
        })?;
        self.finish(id)?;
        self.used(&*opened, &chosen.item_id, Some(passkey_id));
        Ok(signed)
    }

    /// The member would rather use a password: the same ask goes on as a fill of the page's boxes.
    ///
    /// # Errors
    /// The ask ended, or its page has no password box.
    pub fn use_password(&self, id: &str) -> Answer<()> {
        let mut slot = self.slot();
        let session = slot
            .as_mut()
            .filter(|session| session.id == id)
            .ok_or(Refusal::Ended)?;
        if !matches!(&session.ask, Ask::PasskeyUse(ask) if ask.password_too) {
            return Err(Refusal::Ended);
        }
        session.ask = Ask::Fill {
            boxes: Boxes {
                username: true,
                password: true,
                code: false,
            },
            all: true,
        };
        Ok(())
    }

    fn slot(&self) -> std::sync::MutexGuard<'_, Option<Session>> {
        let now_ms = self.0.now_ms();
        let mut slot = self
            .0
            .slot()
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if slot.as_ref().is_some_and(|session| {
            session.left_ms(now_ms) <= 0
                || (session.copy.is_some() && session.copy != self.0.settings().1)
        }) {
            *slot = None;
        }
        slot
    }

    fn with<T>(&self, id: &str, read: impl FnOnce(&Session) -> Answer<T>) -> Answer<T> {
        let slot = self.slot();
        let session = slot
            .as_ref()
            .filter(|session| session.id == id)
            .ok_or(Refusal::Ended)?;
        read(session)
    }

    fn with_new<T>(&self, id: &str, read: impl FnOnce(&PasskeyNew) -> Answer<T>) -> Answer<T> {
        self.with(id, |session| match &session.ask {
            Ask::PasskeyNew(ask) => read(ask),
            _ => Err(Refusal::Ended),
        })
    }

    fn usable(&self, id: &str) -> Answer<(Arc<dyn Opened>, Vec<PasskeyRef>)> {
        let (opened, site, allow) = self.with(id, |session| match &session.ask {
            Ask::PasskeyUse(ask) => Ok((session.opened()?, ask.site.clone(), ask.allow.clone())),
            _ => Err(Refusal::Ended),
        })?;
        let mut found = opened.passkeys(&site)?;
        found.retain(|passkey| {
            passkey
                .credential_id
                .as_ref()
                .is_some_and(|credential| allow.is_empty() || allow.contains(credential))
        });
        found.sort_by_cached_key(|passkey| {
            let used_ms = passkey
                .last_used_at
                .as_deref()
                .and_then(centraid_vault::clock::parse_iso_ms);
            (
                std::cmp::Reverse(used_ms.max(Some(passkey.changed_ms))),
                account_of(passkey),
                std::cmp::Reverse(passkey.passkey_id.clone()),
            )
        });
        self.with(id, |_| Ok((opened, found)))
    }

    /// Claim the approval once, after preparing the change. Never hold the slot across a vault write.
    fn keep(&self, id: &str, change: Change) -> Answer<()> {
        let opened = {
            let mut slot = self.slot();
            let session = slot
                .as_mut()
                .filter(|session| session.id == id)
                .ok_or(Refusal::Ended)?;
            session.opened.take().ok_or(Refusal::Closed)?
        };
        if let Err(error) = opened.keep(change) {
            if let Some(session) = self.slot().as_mut().filter(|session| session.id == id) {
                session.opened = Some(opened);
            }
            return Err(error);
        }
        self.end(id);
        Ok(())
    }

    /// Note the use. The page has its answer either way: a note that could not be kept is only a
    /// date that is too old.
    fn used(&self, opened: &dyn Opened, item_id: &str, passkey_id: Option<&str>) {
        let change = Change::Used {
            item_id: item_id.to_owned(),
            passkey_id: passkey_id.map(str::to_owned),
            at: centraid_vault::clock::format_iso_ms(self.0.now_ms()),
        };
        if let Err(error) = opened.keep(change) {
            tracing::warn!(%error, "a use of a login was not noted");
        }
    }
}

/// The ids of the items kept for `place`.
fn here(opened: &dyn Opened, place: &Place) -> Answer<BTreeSet<String>> {
    place
        .address
        .as_ref()
        .map_or_else(|| Ok(BTreeSet::new()), |address| opened.at(address))
}

fn new_item(place: &Place, username: &str, password: Option<&Zeroizing<String>>) -> NewItem {
    NewItem {
        item_id: new_id(),
        title: place.name(),
        address: place
            .address
            .as_ref()
            .map(Address::kept)
            .unwrap_or_default(),
        username: username.to_owned(),
        password: password.map(|plain| Secret::of(plain)),
    }
}

impl Session {
    fn left_ms(&self, now_ms: i64) -> i64 {
        self.touched_ms
            .saturating_add(LOCKER_IDLE_MS)
            .saturating_sub(now_ms)
    }

    fn opened(&self) -> Answer<Arc<dyn Opened>> {
        self.opened.clone().ok_or(Refusal::Closed)
    }

    fn boxes(&self) -> Answer<Boxes> {
        match &self.ask {
            Ask::Fill { boxes, .. } => Ok(*boxes),
            _ => Err(Refusal::Ended),
        }
    }
}

fn new_id() -> String {
    centraid_vault::Ids::next(&centraid_vault::clock::ClockIds::system())
}

fn account_of(passkey: &PasskeyRef) -> String {
    [&passkey.user_name, &passkey.display_name]
        .into_iter()
        .flatten()
        .find(|name| !name.is_empty())
        .cloned()
        .unwrap_or_default()
}

fn incomplete(detail: &str) -> CoreError {
    CoreError::InvalidRequest {
        detail: detail.to_owned(),
    }
}

/// The site a passkey is for, once the page or app is known to be that site.
fn site_of(client: Option<&wire::LockerPasskeyClient>, site: &str) -> Result<(String, Client)> {
    let client = client.ok_or_else(|| incomplete("a passkey ask states what is signed"))?;
    let no_page = client.origin.is_empty() || client.origin.starts_with("android:apk-key-hash:");
    let allowed =
        client.site_checked && no_page || addresses::passkey_allowed(site, &client.origin);
    let kept = addresses::passkey_site(site)
        .filter(|_| allowed)
        .ok_or_else(|| incomplete("a passkey is only for the site its page belongs to"))?;
    let hash = <[u8; HASH_BYTES]>::try_from(client.client_data_hash.as_slice()).ok();
    let signed = match (hash, client.challenge.is_empty()) {
        (Some(hash), true) => Client::Hash(hash),
        (None, false) if client.client_data_hash.is_empty() && !client.origin.is_empty() => {
            Client::Asked {
                challenge: client.challenge.clone(),
                origin: client.origin.clone(),
            }
        }
        _ => {
            return Err(incomplete(
                "a passkey ask carries a 32-byte hash, or a challenge and its origin",
            ));
        }
    };
    Ok((kept, signed))
}

fn passkey_new(ask: &wire::LockerPasskeyNewAsk) -> Result<(Place, Ask)> {
    let (site, client) = site_of(ask.client.as_ref(), &ask.site)?;
    if !ask.algorithms.contains(&passkey::ES256) {
        return Err(incomplete("this site takes no key that can be made here"));
    }
    if ask.user_handle.is_empty() || ask.user_handle.len() > MOST_HANDLE_BYTES {
        return Err(incomplete("a passkey names its account in 1 to 64 bytes"));
    }
    Ok((
        site_place(&site),
        Ask::PasskeyNew(PasskeyNew {
            client,
            site,
            site_name: clean(&ask.site_name),
            user_handle: ask.user_handle.clone(),
            user_name: clean(&ask.user_name),
            display_name: clean(&ask.display_name),
            exclude: ask.exclude.iter().map(|id| passkey::encode(id)).collect(),
        }),
    ))
}

fn passkey_use(ask: &wire::LockerPasskeyUseAsk) -> Result<(Place, PasskeyUse)> {
    let (site, client) = site_of(ask.client.as_ref(), &ask.site)?;
    Ok((
        site_place(&site),
        PasskeyUse {
            client,
            site,
            allow: ask.allow.iter().map(|id| passkey::encode(id)).collect(),
            password_too: ask.password_too,
        },
    ))
}

fn site_place(site: &str) -> Place {
    Place {
        address: Address::parse(&format!("https://{site}")),
        app_name: String::new(),
    }
}
