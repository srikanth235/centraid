//! Screen builders turn read results into rooms and handle their events without retaining rebuildable state.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::read::{Answer, Args, RELOAD_CAP, Read, ReadContext, ReadDecl};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use super::door::Door;
use super::selector::{Act, Sel};
use super::ui::Ui;
use crate::strings::{Locale, shared};

const EN: Locale = Locale::En;

/// What an event carried, beside the selector it named.
#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    Tap,
    Text(String),
    Integer(i64),
    Flag(bool),
    Option(String),
    Moment(String),
    Canvas(wire::room_canvas_event::Kind),
    /// The shell's answer to an effect this room asked for.
    Effect(wire::ShellEffectResult),
}

/// Where an event sends the member.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Nav {
    #[default]
    Stay,
    Push(String),
    Ask(String),
    /// Ask whether an odd value is right, over this room; "Save anyway" runs the tag.
    Sure(Sure),
    Pop,
    /// Pop, and tell the room under it what the member chose here (`RoomScreen::on_answer`).
    Answer(String),
    /// Pop, and close the rooms under it that belong to the record with this id.
    Leave(String),
    Replace(String),
    /// The room on top is replaced by this one and nothing else changes: the rooms under it stay.
    Swap(String),
    /// Like Swap, but undoing this creation should also close the newly created item's page.
    SwapCreated(String),
    /// Swap for a room opened from Home's plus: what it saves closes it onto Home, and `words` go
    /// into its main field ([`RoomScreen::take_words`]).
    Add {
        route: String,
        words: Option<String>,
    },
}

/// The question asked of an odd value, and the tag "Save anyway" sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sure {
    pub title: String,
    pub body: String,
    pub anyway: String,
}

/// What the status line says after an event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub sentence: String,
    pub undo: bool,
    pub refused: bool,
    /// Given when the line is first drawn (`room::rooms::next_status_seq`); 0 until then.
    pub seq: u64,
}

/// A screen's answer to an event of its own.
#[derive(Debug, Clone, Default)]
pub struct Outcome {
    pub nav: Nav,
    pub status: Option<Status>,
    /// A job for the shell and the tag its answer comes back under (`RoomScreen::on`, `Input::Effect`).
    pub effect: Option<(String, wire::shell_effect::Kind)>,
    pub offer: Option<Offer>,
}

/// A follow-up to the change just made. The actions cover only the additional
/// items. A single Undo restores the initial change and the accepted follow-up.
#[derive(Debug, Clone)]
pub struct Offer {
    pub label: String,
    pub acts: Vec<Act>,
    pub done: String,
}

impl Outcome {
    /// Ask the shell to do `effect`; its answer reaches `on` under `tag`.
    #[must_use]
    pub fn effect(tag: &str, effect: wire::shell_effect::Kind) -> Self {
        Self {
            effect: Some((tag.to_owned(), effect)),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn and_effect(mut self, tag: &str, effect: wire::shell_effect::Kind) -> Self {
        self.effect = Some((tag.to_owned(), effect));
        self
    }

    #[must_use]
    pub fn push(key: &str) -> Self {
        Self {
            nav: Nav::Push(key.to_owned()),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn replace(key: &str) -> Self {
        Self {
            nav: Nav::Replace(key.to_owned()),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn swap(key: &str) -> Self {
        Self {
            nav: Nav::Swap(key.to_owned()),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn pop() -> Self {
        Self {
            nav: Nav::Pop,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn answer(answer: &str) -> Self {
        Self {
            nav: Nav::Answer(answer.to_owned()),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn done(sentence: &str, undo: bool) -> Self {
        Self {
            nav: Nav::Stay,
            status: Some(Status {
                sentence: sentence.to_owned(),
                undo,
                refused: false,
                seq: 0,
            }),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn say(sentence: &str) -> Self {
        Self {
            nav: Nav::Stay,
            status: Some(Status {
                sentence: sentence.to_owned(),
                undo: false,
                refused: false,
                seq: 0,
            }),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn refuse(sentence: &str) -> Self {
        Self {
            nav: Nav::Stay,
            status: Some(Status {
                sentence: sentence.to_owned(),
                undo: false,
                refused: true,
                seq: 0,
            }),
            ..Self::default()
        }
    }
}

/// What a build holds: the selectors it claims, the room's kept state, and the reads it ran.
pub struct Build<'a> {
    /// How deep this room sits in its tab's stack: 1 is a root, which has no back.
    pub depth: usize,
    /// The title of the page this one was opened from, when there is one: what its back key names.
    pub parent: Option<String>,
    pub parent_key: Option<String>,
    pub sel: Sel,
    pub ui: &'a mut Ui,
    pub door: &'a dyn Door,
    reader: Option<centraid_domain::read::Reader>,
    reads: ReadContext,
    watched: std::collections::BTreeSet<&'static str>,
    read_failed: bool,
    clocks: Vec<Clock>,
    dated_rows: BTreeMap<String, RowDate>,
    off_page_picks: BTreeMap<String, bool>,
    unchecked_tail: bool,
}

/// Says one time on a built room again, as of the door's now.
pub(super) type Clock = Box<dyn FnMut(&dyn Door, &mut Cow<'_, wire::Room>) + Send>;
type RowDate = Box<dyn Fn(&dyn Door) -> String + Send>;

fn update_dates(
    door: &dyn Door,
    blocks: &mut [wire::RoomBlock],
    dates: &BTreeMap<String, RowDate>,
) {
    use wire::room_block::Kind;
    for block in blocks {
        match &mut block.kind {
            Some(Kind::Row(row)) => {
                if let Some(say) = dates.get(&row.selector_id) {
                    row.meta = say(door);
                }
            }
            Some(Kind::Section(section)) => update_dates(door, &mut section.blocks, dates),
            _ => {}
        }
    }
}

/// What a build leaves the runtime beside the room.
pub(super) struct Parts {
    pub sel: Sel,
    pub reads: ReadContext,
    pub watched: BTreeSet<&'static str>,
    pub read_failed: bool,
    pub clocks: Vec<Clock>,
}

#[derive(Clone, Copy)]
pub(super) enum LastPage {
    Trim,
    Keep,
}

fn unique_cursors() -> impl FnMut(&str) -> bool {
    let mut seen = BTreeSet::new();
    move |cursor| seen.insert(cursor.to_owned())
}

fn walk_pages<R>(
    limit: usize,
    last: LastPage,
    mut accept_cursor: impl FnMut(&str) -> bool,
    mut fetch: impl FnMut(Option<String>) -> Result<Answer<R>, super::door::Refused>,
) -> Result<Answer<R>, super::door::Refused> {
    let mut rows = Vec::new();
    let mut next = None;
    while rows.len() < limit {
        let page = fetch(next)?;
        next = page.next;
        if let Some(cursor) = &next
            && (page.rows.is_empty() || !accept_cursor(cursor))
        {
            return Err(super::door::Refused(shared::read_failed(EN)));
        }
        rows.extend(page.rows);
        if next.is_none() {
            break;
        }
    }
    if matches!(last, LastPage::Trim) {
        rows.truncate(limit);
    }
    Ok(Answer { rows, next })
}

impl<'a> Build<'a> {
    pub fn new(ui: &'a mut Ui, door: &'a dyn Door, depth: usize) -> Self {
        let mut sel = Sel::new();
        sel.page_turns.clone_from(&ui.page_turns);
        Self {
            depth,
            parent: None,
            parent_key: None,
            sel,
            ui,
            door,
            reader: None,
            reads: ReadContext::new(),
            watched: std::collections::BTreeSet::new(),
            read_failed: false,
            clocks: Vec::new(),
            dated_rows: BTreeMap::new(),
            off_page_picks: BTreeMap::new(),
            unchecked_tail: false,
        }
    }

    /// The room says how long ago something was. `say` puts it on the built room again each minute,
    /// from what this build read, so it must not read the vault.
    pub fn clock(&mut self, say: impl Fn(&dyn Door, &mut wire::Room) + Send + 'static) {
        self.clocks
            .push(Box::new(move |door, room| say(door, room.to_mut())));
    }

    // Keep a long list or editor borrowed on every tick except a change of local day.
    pub(super) fn day_clock(&mut self, say: impl Fn(&dyn Door, &mut wire::Room) + Send + 'static) {
        let mut day = self.door.today();
        self.clocks.push(Box::new(move |door, room| {
            let today = door.today();
            if day != today {
                day = today;
                say(door, room.to_mut());
            }
        }));
    }

    pub(super) fn dated_meta(
        &mut self,
        key: &str,
        say: impl Fn(&dyn Door) -> String + Send + 'static,
    ) -> String {
        let meta = say(self.door);
        self.dated_rows.insert(key.to_owned(), Box::new(say));
        meta
    }

    /// What the back key names: the page below this one, else `fallback` (a page opened alone).
    #[must_use]
    pub fn parent_or(&self, fallback: &str) -> String {
        self.parent.clone().unwrap_or_else(|| fallback.to_owned())
    }

    /// Record that `read` ran for this room: a commit that wrote one of its tables reloads it.
    pub fn read(&mut self, read: &ReadDecl) {
        self.reads.record(read);
    }

    /// Run `with`, and give what it read, for [`Self::again`].
    pub(super) fn noting<T>(&mut self, with: impl FnOnce(&mut Self) -> T) -> (T, ReadContext) {
        let before = std::mem::take(&mut self.reads);
        let out = with(self);
        let noted = std::mem::replace(&mut self.reads, before);
        self.reads.add(&noted);
        (out, noted)
    }

    /// The room still shows what an earlier build read.
    pub(super) fn again(&mut self, noted: &ReadContext) {
        self.reads.add(noted);
    }

    pub fn reader(&mut self) -> Result<&centraid_domain::read::Reader, super::door::Refused> {
        if self.reader.is_none() {
            match self.door.reader() {
                Ok(reader) => self.reader = Some(reader),
                Err(error) => {
                    self.read_failed = true;
                    return Err(error);
                }
            }
        }
        Ok(self.reader.as_ref().expect("reader just initialized"))
    }

    /// Run a registered read through the door and record its tables for auto-reload.
    ///
    /// # Errors
    /// The door's or reader's refusal.
    pub fn run<R: 'static>(
        &mut self,
        read: &centraid_domain::read::Read<R>,
        args: &centraid_domain::read::Args,
    ) -> Result<centraid_domain::read::Answer<R>, super::door::Refused> {
        self.reads.record(&read.decl);
        let result = match self.reader() {
            Ok(reader) => reader.run(read, args),
            Err(error) => return Err(error),
        };
        if result.is_err() {
            self.read_failed = true;
        }
        result.map_err(super::door::Refused::unread)
    }

    /// Reload a paged read up to `loaded` rows using bounded cursor pages, and record its tables
    /// for auto-reload. The initial page may use the registered reload cap; later pages use the
    /// read's own bound so a More selector never repeats the capped prefix.
    ///
    /// # Errors
    /// The door's or reader's refusal.
    pub fn reload<R: 'static>(
        &mut self,
        read: &Read<R>,
        args: &Args,
        loaded: usize,
    ) -> Result<Answer<R>, super::door::Refused> {
        let target = loaded.max(read.decl.bound);
        self.load_pages(
            read,
            args,
            target,
            LastPage::Keep,
            Some(target.min(RELOAD_CAP)),
        )
    }

    pub(super) fn selectable<R: 'static>(
        &mut self,
        read: &Read<R>,
        args: &Args,
        loaded: usize,
        key: impl Fn(&R) -> (&str, bool),
    ) -> Result<Answer<R>, super::door::Refused> {
        self.selectable_when(read, args, loaded, key, |_| true)
    }

    pub(super) fn selectable_when<R: 'static>(
        &mut self,
        read: &Read<R>,
        args: &Args,
        loaded: usize,
        key: impl Fn(&R) -> (&str, bool),
        eligible: impl Fn(&R) -> bool,
    ) -> Result<Answer<R>, super::door::Refused> {
        let visible = self.reload(read, args, loaded)?;
        if self.ui.picked_count() == 0 || visible.next.is_none() {
            return Ok(visible);
        }
        let mut missing = self.ui.picked().map(str::to_owned).collect::<BTreeSet<_>>();
        for row in &visible.rows {
            missing.remove(key(row).0);
            if missing.is_empty() {
                return Ok(visible);
            }
        }
        let mut cursor = visible.next.clone();
        let mut remaining = centraid_domain::action::MAX_TARGETS;
        while remaining > 0
            && !missing.is_empty()
            && let Some(after) = cursor.take()
        {
            let page = self.run(read, &args.clone().after(after))?;
            remaining = remaining.saturating_sub(page.rows.len().max(1));
            cursor = page.next;
            for row in &page.rows {
                let (id, starred) = key(row);
                if let Some(picked) = missing.take(id)
                    && eligible(row)
                {
                    self.off_page_picks.insert(picked, starred);
                }
            }
        }
        self.unchecked_tail |= cursor.is_some() && !missing.is_empty();
        Ok(visible)
    }

    /// Learn which of `ids` have an alert, so that their menus offer Snooze.
    pub(super) fn know_alerts(&mut self, ids: impl IntoIterator<Item = String>) {
        self.watch(&["reminder"]);
        let ids: Vec<String> = ids.into_iter().collect();
        self.sel
            .set_alerting(self.door.alerting(&ids).unwrap_or_default());
    }

    pub(super) fn list(&mut self, ids: impl IntoIterator<Item = String>) {
        if self.off_page_picks.is_empty() && !self.unchecked_tail {
            self.ui.list(ids);
            return;
        }
        let ids = ids.into_iter().collect::<Vec<_>>();
        self.off_page_picks.retain(|id, _| !ids.contains(id));
        self.ui.checked_list(
            ids,
            self.off_page_picks.keys().cloned().collect(),
            self.unchecked_tail,
        );
    }

    pub(super) fn off_page_starred(&self) -> bool {
        self.off_page_picks.values().all(|starred| *starred)
    }

    pub(super) fn pages<R: 'static>(
        &mut self,
        read: &Read<R>,
        args: &Args,
        limit: usize,
        last: LastPage,
    ) -> Result<Answer<R>, super::door::Refused> {
        self.load_pages(read, args, limit, last, None)
    }

    /// Every row of a paged read: for a lookup, or a native menu, which holds each choice.
    ///
    /// # Errors
    /// The door's or reader's refusal.
    pub(super) fn all<R: 'static>(
        &mut self,
        read: &Read<R>,
        args: &Args,
    ) -> Result<Vec<R>, super::door::Refused> {
        self.pages(read, args, usize::MAX, LastPage::Keep)
            .map(|answer| answer.rows)
    }

    /// How many items of `kind` are not in Trash: a list that is read in pages says them all.
    pub(super) fn live_of_kind(&mut self, kind: &str) -> Result<u64, super::door::Refused> {
        self.run(
            &centraid_domain::apps::entity::LIVE_OF_KIND,
            &Args::new().text("kind", kind),
        )
        .map(|answer| answer.rows.first().map_or(0, |count| count.unsigned_abs()))
    }

    fn load_pages<R: 'static>(
        &mut self,
        read: &Read<R>,
        args: &Args,
        limit: usize,
        last: LastPage,
        initial_limit: Option<usize>,
    ) -> Result<Answer<R>, super::door::Refused> {
        self.reads.record(&read.decl);
        let reader = self.reader()?;
        let result = walk_pages(limit, last, unique_cursors(), |cursor| {
            match (cursor, initial_limit) {
                (Some(cursor), _) => reader.run(read, &args.clone().after(cursor)),
                (None, Some(count)) => reader.reload(read, args, count),
                (None, None) => reader.run(read, args),
            }
            .map_err(super::door::Refused::unread)
        });
        self.read_failed |= result.is_err();
        result
    }

    /// Reload when a commit writes any of `tables`, for what the room read through the core's own
    /// doors and not through a registered read (the backup status reads the `backup` ledger and
    /// the vault's `blob` rows).
    pub fn watch(&mut self, tables: &[&'static str]) {
        self.watched.extend(tables.iter().copied());
    }

    pub(super) fn into_parts(mut self) -> Parts {
        if !self.dated_rows.is_empty() {
            let dates = std::mem::take(&mut self.dated_rows);
            self.day_clock(move |door, room| {
                if let Some(wire::room::State::Ready(ready)) = &mut room.state {
                    update_dates(door, &mut ready.blocks, &dates);
                }
            });
        }
        Parts {
            sel: self.sel,
            reads: self.reads,
            watched: self.watched,
            read_failed: self.read_failed,
            clocks: self.clocks,
        }
    }
}

/// What an event may do beside returning an [`Outcome`].
pub struct Event<'a> {
    pub ui: &'a mut Ui,
    pub door: &'a dyn Door,
}

pub trait RoomScreen: Send {
    /// The room's stable identity (keep-my-place and snapshots; never shown, never routed on).
    fn key(&self) -> String;

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room;

    /// Discard cached read results after a commit affects this room, even when covered.
    fn invalidate_reads(&mut self) {}

    /// Force sensitive screens to their closed state after a lifecycle relock failure.
    fn force_locked_wall(&mut self) {}

    /// A sheet whose successes are said on the page it closes onto, never inside the sheet.
    fn quiet_status(&self) -> bool {
        false
    }

    /// A sheet that is a page's details: opened alone, Back leaves for the app's first page.
    fn leaves_for_app_page(&self) -> bool {
        false
    }

    /// Whether leaving a room without a form would throw away what the member has done in it.
    fn unsaved(&self, ui: &Ui) -> bool {
        let _ = ui;
        false
    }

    /// The member said to throw away what `unsaved` asked about.
    fn discarded(&mut self, door: &dyn Door) {
        let _ = door;
    }

    /// What a page opened again under this key takes up where it was left, until the app closes.
    fn kept(&self) -> Option<String> {
        None
    }

    fn take_up(&mut self, kept: &str) {
        let _ = kept;
    }

    /// Drop transient, non-persisted values before this room is covered or left.
    fn clear_ephemeral(&mut self) {}

    fn stale_moment(&self, _selector: &str) -> bool {
        false
    }

    /// An event that is the screen's own: a `Handler::Tag`, a field's change, a canvas event.
    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        let _ = (e, tag, input);
        Outcome::default()
    }

    /// The words Home's plus hands a new form, for its main field exactly as they were typed.
    fn take_words(&mut self, e: &mut Event<'_>, words: &str) {
        let _ = (e, words);
    }

    /// A room opened from this one closed with an answer ([`Nav::Answer`]); it is drawn again next.
    fn on_answer(&mut self, door: &dyn Door, answer: &str) {
        let _ = (door, answer);
    }

    /// The assistant's stream (`Event.assist`). `Some` draws the room again, with the outcome's
    /// status line and effect; its navigation is ignored.
    fn on_assist(&mut self, e: &mut Event<'_>, event: &wire::AssistEvent) -> Option<Outcome> {
        let _ = (e, event);
        None
    }

    /// The phone's facts changed or a model transfer moved (`Door::device_facts`,
    /// `Door::download_progress`). Answered as [`Self::on_assist`].
    fn on_device(&mut self, e: &mut Event<'_>) -> Option<Outcome> {
        let _ = e;
        None
    }
}

pub type Factory = Box<dyn Fn(&str) -> Option<Box<dyn RoomScreen>> + Send + Sync>;

/// Every room the shell can ask for by key.
#[derive(Default)]
pub struct Registry {
    factories: Vec<Factory>,
}

impl Registry {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with(mut self, factory: Factory) -> Self {
        self.factories.push(factory);
        self
    }

    /// A room named exactly `key`.
    #[must_use]
    pub fn exact(
        self,
        key: &'static str,
        make: impl Fn() -> Box<dyn RoomScreen> + Send + Sync + 'static,
    ) -> Self {
        self.with(Box::new(move |asked| (asked == key).then(&make)))
    }

    #[must_use]
    pub fn make(&self, key: &str) -> Option<Box<dyn RoomScreen>> {
        self.factories.iter().find_map(|factory| factory(key))
    }

    #[must_use]
    pub fn merge(mut self, other: Self) -> Self {
        self.factories.extend(other.factories);
        self
    }
}

#[cfg(test)]
mod paging_tests {
    use super::*;

    #[test]
    fn a_short_last_page_and_a_limit_inside_a_page() {
        for (limit, last, expected) in [
            (6, LastPage::Trim, vec![1, 2, 3]),
            (1, LastPage::Trim, vec![1]),
            (1, LastPage::Keep, vec![1, 2]),
        ] {
            let answer = walk_pages(limit, last, unique_cursors(), |after| {
                Ok(if after.is_none() {
                    Answer {
                        rows: vec![1, 2],
                        next: Some("second".to_owned()),
                    }
                } else {
                    assert_eq!(after.as_deref(), Some("second"));
                    Answer {
                        rows: vec![3],
                        next: None,
                    }
                })
            })
            .unwrap();
            assert_eq!(answer.rows, expected);
            assert_eq!(answer.next.is_some(), limit == 1);
        }
    }

    #[test]
    fn a_cursor_cannot_recur_even_after_an_intervening_page() {
        let mut cursors = ["a", "b", "a"].into_iter();
        let answer = walk_pages(5, LastPage::Keep, unique_cursors(), |_| {
            Ok(Answer {
                rows: vec![1],
                next: cursors.next().map(str::to_owned),
            })
        });
        assert!(answer.is_err());
    }
}
