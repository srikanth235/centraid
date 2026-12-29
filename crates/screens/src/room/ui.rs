//! WHAT A ROOM KEEPS BETWEEN BUILDS (app-plane §5, §6): the search field, the selection, the
//! checked filter items, the root lens, how far the room is scrolled and its text fields. The
//! builder reads it; events change it; keep-my-place saves and restores part of it.

use std::collections::{BTreeMap, BTreeSet};

use centraid_api_proto::core_v1 as wire;
use centraid_domain::action::MAX_TARGETS;
use centraid_search::page::PageCursor;
use centraid_search::runner::{Batch, Job};
use centraid_search::{SearchRequest, Target};

use super::field::Fields;

/// How far a room is scrolled: the first visible row, and 0–999 of how far past it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scroll {
    pub anchor: String,
    pub fraction_milli: u32,
}

/// What a room saves on push and restores on pop. In memory only.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Place {
    pub scroll: Option<Scroll>,
    pub search_term: String,
    pub search_open: bool,
    pub filters: Vec<String>,
    pub lens: String,
}

impl Place {
    #[must_use]
    pub fn wire(&self) -> wire::RoomPlace {
        let (anchor, fraction) = self
            .scroll
            .as_ref()
            .map_or((String::new(), 0), |s| (s.anchor.clone(), s.fraction_milli));
        wire::RoomPlace {
            anchor_selector_id: anchor,
            anchor_fraction_milli: fraction,
            search_term: self.search_term.clone(),
            filter_selector_ids: self.filters.clone(),
            lens: self.lens.clone(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Ui {
    pub(super) inline: super::inline::Editor,
    pub(super) chat_origin: ChatOrigin,
    search_open: bool,
    pub search_pending: bool,
    pub search_indexing: bool,
    pub search_scope: String,
    pub search_today: String,
    pub search_private: bool,
    pub search_channel: u64,
    search_generation: u64,
    search_job: Option<Job>,
    search_run: u64,
    search_stale: bool,
    search_kinds: Vec<String>,
    term: String,
    search_query: String,
    search_applied: String,
    search_after: Option<PageCursor>,
    search_next: Option<PageCursor>,
    search_page_loaded: bool,
    pub search_page_failed: bool,
    search_hits: Vec<Target>,
    search_buffered: Vec<Target>,
    search_refresh_limit: usize,
    search_corrected: String,
    selecting: bool,
    picked: BTreeSet<String>,
    listed: Vec<String>,
    listed_here: usize,
    filters: BTreeSet<String>,
    lens: Option<String>,
    scroll: Option<Scroll>,
    pub fields: Fields,
    pub around_all: bool,
    pub linked_loaded: usize,
    pub(super) page_turns: BTreeMap<String, u32>,
}

#[derive(Debug, Clone, Default)]
pub(super) struct ChatOrigin {
    pub focused: String,
    pub visible: Vec<String>,
}

pub(super) fn detail_entity_id(route: &str) -> Option<&str> {
    let route = route.split_once("/in/").map_or(route, |(photo, _)| photo);
    let (kind, id) = route.rsplit_once('/')?;
    if !matches!(
        kind,
        "person"
            | "people/person"
            | "calendar/event"
            | "reminders/task"
            | "money/txn"
            | "money/account"
            | "notes/note"
            | "docs/doc"
            | "photos/photo"
            | "health/workout"
    ) {
        return None;
    }
    (!id.is_empty()).then_some(id)
}

impl Ui {
    pub(super) fn origin_for_chat(
        &self,
        route: &str,
        handlers: &super::selector::HandlerMap,
    ) -> ChatOrigin {
        use super::selector::Handler;
        let app = route.split('/').next().unwrap_or_default();
        if self.search_private
            || !matches!(
                app,
                "home"
                    | "people"
                    | "person"
                    | "calendar"
                    | "reminders"
                    | "money"
                    | "notes"
                    | "docs"
                    | "photos"
                    | "health"
            )
        {
            return ChatOrigin::default();
        }
        let focused = detail_entity_id(route).unwrap_or_default().to_owned();
        let anchor = self
            .scroll
            .as_ref()
            .and_then(|s| handlers.get(&s.anchor))
            .and_then(|h| match h {
                Handler::Open(route) | Handler::OpenSearchResult(route) => detail_entity_id(route),
                Handler::Pick(id) => Some(id.as_str()),
                _ => None,
            });
        let visible = if self.search_open && !self.term.is_empty() {
            self.search_hits
                .iter()
                .filter(|hit| !hit.entity.starts_with("locker"))
                .map(|hit| &hit.id)
                .skip_while(|id| anchor.is_some_and(|a| a != id.as_str()))
                .take(6)
                .cloned()
                .collect()
        } else {
            let rows = if self.listed_here == 0 {
                handlers.rows.as_slice()
            } else {
                &self.listed[..self.listed_here]
            };
            let mut seen = BTreeSet::new();
            rows.iter()
                .skip_while(|id| anchor.is_some_and(|a| a != id.as_str()))
                .filter(|id| seen.insert(id.as_str()))
                .take(6)
                .cloned()
                .collect()
        };
        ChatOrigin { focused, visible }
    }
    #[must_use]
    pub fn search_open(&self) -> bool {
        self.search_open
    }

    #[must_use]
    pub fn search_term(&self) -> &str {
        &self.term
    }

    pub fn open_search(&mut self) {
        if !self.search_open {
            self.search_generation = self.search_generation.wrapping_add(1);
            self.fields.reset("search", self.term.clone());
        }
        self.search_open = true;
    }

    #[must_use]
    pub fn search_selector_id(&self) -> String {
        format!("search/input/{}", self.search_generation)
    }

    pub fn set_term(&mut self, term: &str) {
        if self.term.trim() != term.trim() {
            self.clear_search_results();
            self.search_private = false;
        }
        self.search_open = true;
        term.clone_into(&mut self.term);
    }

    pub fn search_query(&self) -> &str {
        &self.search_query
    }

    pub fn search_applied(&self) -> &str {
        &self.search_applied
    }

    pub fn search_after(&self) -> Option<&PageCursor> {
        self.search_after.as_ref()
    }

    pub fn has_more_search_hits(&self) -> bool {
        self.search_next.is_some() || !self.search_buffered.is_empty()
    }

    pub(super) fn buffered_picks(&self) -> impl Iterator<Item = &Target> {
        self.search_buffered
            .iter()
            .filter(|hit| self.is_picked(&hit.id))
    }

    pub fn search_page_loaded(&self) -> bool {
        self.search_page_loaded
    }

    pub fn search_hits(&self) -> &[Target] {
        &self.search_hits
    }

    pub fn search_corrected(&self) -> &str {
        &self.search_corrected
    }

    pub fn begin_search(&mut self, query: &str) {
        if self.search_query != query {
            self.clear_search_results();
            self.search_query = query.to_owned();
            self.search_applied = query.to_owned();
        }
    }

    pub fn set_search_correction(&mut self, corrected: &str) {
        self.search_applied = corrected.to_owned();
        self.search_corrected = corrected.to_owned();
        self.search_after = None;
        self.search_next = None;
        self.search_page_loaded = false;
        self.search_page_failed = false;
        self.search_hits.clear();
        self.search_buffered.clear();
    }

    /// The search this room is waiting for, or the one it has to ask for now. `None` when the
    /// results shown are those of the last finished search and nothing it covers has changed.
    pub fn next_search(&mut self, home: bool, kinds: &[&str], page: usize) -> Option<Job> {
        if !self.picked.is_empty()
            && self.search_job.as_ref().is_some_and(|job| {
                job.refresh && job.request.page.limit == self.search_refresh_limit
            })
        {
            self.search_job = None;
            self.search_stale = true;
        }
        if self.search_job.is_none() && (!self.search_page_loaded || self.search_stale) {
            let refresh = self.search_page_loaded;
            if refresh {
                self.search_after = None;
            }
            self.search_stale = false;
            self.search_kinds = kinds.iter().map(|kind| (*kind).to_owned()).collect();
            self.search_run += 1;
            self.search_refresh_limit = page.max(self.search_hits.len());
            let limit = if refresh && !self.picked.is_empty() {
                self.search_refresh_limit.saturating_add(page)
            } else if refresh {
                self.search_refresh_limit
            } else {
                page
            };
            let mut request =
                SearchRequest::across(self.search_kinds.clone(), &self.search_applied, limit);
            request.page.after.clone_from(&self.search_after);
            self.search_job = Some(Job {
                channel: self.search_channel,
                run: self.search_run,
                refresh,
                request,
                home,
            });
        }
        self.search_job.clone()
    }

    /// The job is over; true when it only checked results that were already shown.
    pub fn finish_search(&mut self) -> bool {
        self.search_pending = false;
        self.search_job.take().is_some_and(|job| job.refresh)
    }

    /// Something was written: true when the open search looks through it and has to be asked again
    /// now. One already running is asked once more when it ends, however much is written meanwhile.
    pub fn search_changed(&mut self, change: &str) -> bool {
        let covered = self.search_open
            && !self.search_query.is_empty()
            && centraid_vault::index::search_covers(&self.search_kinds, change);
        self.search_stale |= covered;
        covered && self.search_job.is_none()
    }

    pub fn accept_search(&mut self, batch: Batch) {
        // Home asks for a limit per app. Its grouped results have no next page
        // on which to show a match buffered past a single app's limit.
        let grouped_home =
            self.search_job.as_ref().is_some_and(|job| job.home) && batch.scope.is_empty();
        let shown = self.finish_search();
        if self.search_after.is_none() {
            self.search_hits.clear();
            self.search_buffered.clear();
        }
        self.search_indexing = batch.indexing && (self.search_indexing || !shown);
        self.search_scope = batch.scope;
        self.search_corrected = batch.corrected;
        self.append_search_page(batch.page.rows, batch.page.next);
        if shown && !grouped_home && self.search_hits.len() > self.search_refresh_limit {
            self.search_buffered = self.search_hits.split_off(self.search_refresh_limit);
        }
    }

    pub fn append_search_page(&mut self, hits: Vec<Target>, next: Option<PageCursor>) {
        for hit in hits {
            if !self.search_hits.iter().any(|old| old.id == hit.id) {
                self.search_hits.push(hit);
            }
        }
        self.search_next = next;
        self.search_page_loaded = true;
    }

    pub fn advance_search_page(&mut self) -> bool {
        if !self.search_buffered.is_empty() {
            self.search_hits.append(&mut self.search_buffered);
            self.search_stale |= self.search_job.take().is_some();
            return true;
        }
        let Some(next) = self.search_next.take() else {
            return false;
        };
        self.search_after = Some(next);
        self.search_page_loaded = false;
        self.search_page_failed = false;
        self.search_stale |= self.search_job.take().is_some();
        true
    }

    /// A page after the first could not be read: the results stay and the same page is offered again.
    pub fn keep_after_failed_page(&mut self) -> bool {
        if self.search_after.is_none() {
            return false;
        }
        self.search_next.clone_from(&self.search_after);
        self.search_page_loaded = true;
        self.search_page_failed = true;
        true
    }

    /// Search for the typed words again from nothing: what "Try again" does.
    pub fn restart_search(&mut self) {
        self.clear_search_results();
    }

    fn clear_search_results(&mut self) {
        self.search_query.clear();
        self.search_applied.clear();
        self.search_after = None;
        self.search_next = None;
        self.search_page_loaded = false;
        self.search_page_failed = false;
        self.search_hits.clear();
        self.search_buffered.clear();
        self.search_corrected.clear();
        self.search_pending = false;
        self.search_indexing = false;
        self.search_scope.clear();
        self.search_job = None;
        self.search_stale = false;
    }

    pub fn close_search(&mut self) {
        self.search_open = false;
        self.search_private = false;
        self.term.clear();
        self.clear_search_results();
    }

    #[must_use]
    pub fn selecting(&self) -> bool {
        self.selecting
    }

    pub fn select_mode(&mut self, on: bool) {
        self.selecting = on;
        if !on {
            self.picked.clear();
        }
    }

    pub fn pick(&mut self, id: &str) -> bool {
        if self.picked.remove(id) {
            return false;
        }
        if self.picked.len() == MAX_TARGETS {
            return true;
        }
        self.picked.insert(id.to_owned());
        false
    }

    pub(super) fn has_rows(&self) -> bool {
        self.listed_here > 0
    }

    #[must_use]
    pub(super) fn listed_here(&self, id: &str) -> bool {
        self.listed[..self.listed_here]
            .iter()
            .any(|listed| listed == id)
    }

    /// Make `id` picked or not picked, the way a drag across tiles sets a run. True when the target
    /// set is full and the pick was refused.
    pub fn set_picked(&mut self, id: &str, on: bool) -> bool {
        if !self.selecting || !self.listed_here(id) {
            return false;
        }
        if !on {
            self.picked.remove(id);
            return false;
        }
        if self.picked.contains(id) {
            return false;
        }
        if self.picked.len() == MAX_TARGETS {
            return true;
        }
        self.picked.insert(id.to_owned());
        false
    }

    #[must_use]
    pub fn is_picked(&self, id: &str) -> bool {
        self.picked.contains(id)
    }

    #[must_use]
    pub fn picked_count(&self) -> usize {
        self.picked.len()
    }

    /// The ids the target set holds, in a stable order.
    pub fn picked(&self) -> impl Iterator<Item = &str> {
        self.picked.iter().map(String::as_str)
    }

    /// What the room lists now: what "select all" takes. The builder says it on each build.
    pub fn list(&mut self, ids: impl IntoIterator<Item = String>) {
        let retained = self.buffered_picks().map(|hit| hit.id.clone()).collect();
        self.list_window(ids, retained);
    }

    pub(super) fn list_window(
        &mut self,
        ids: impl IntoIterator<Item = String>,
        retained: Vec<String>,
    ) {
        self.checked_list(ids, retained, self.search_next.is_some());
    }

    pub(super) fn checked_list(
        &mut self,
        ids: impl IntoIterator<Item = String>,
        retained: Vec<String>,
        unchecked_tail: bool,
    ) {
        self.listed = ids.into_iter().collect();
        self.listed_here = self.listed.len();
        self.listed.extend(retained);
        let before = self.picked.len();
        self.picked.retain(|id| self.listed.contains(id));
        if unchecked_tail && self.picked.len() != before {
            self.picked.clear();
            self.listed.truncate(self.listed_here);
        }
    }

    pub(super) fn pick_all_limit(&self) -> Option<usize> {
        (self.listed.len() > MAX_TARGETS).then_some(MAX_TARGETS)
    }

    pub fn pick_all(&mut self) -> bool {
        for id in &self.listed[..self.listed_here] {
            if self.picked.len() == MAX_TARGETS {
                break;
            }
            self.picked.insert(id.clone());
        }
        self.pick_all_limit().is_some()
    }

    #[must_use]
    pub fn filtering(&self) -> bool {
        !self.filters.is_empty()
    }

    #[must_use]
    pub fn is_filtered(&self, id: &str) -> bool {
        self.filters.contains(id)
    }

    pub fn toggle_filter(&mut self, id: &str) {
        if !self.filters.remove(id) {
            self.filters.insert(id.to_owned());
        }
    }

    pub fn clear_filters(&mut self) {
        self.filters.clear();
    }

    #[must_use]
    pub fn lens(&self) -> Option<&str> {
        self.lens.as_deref()
    }

    pub fn set_lens(&mut self, lens: &str) {
        self.lens = Some(lens.to_owned());
    }

    pub fn scrolled(&mut self, scroll: Scroll) {
        self.scroll = Some(scroll);
    }

    #[must_use]
    pub fn place(&self) -> Place {
        Place {
            scroll: self.scroll.clone(),
            search_term: self.term.clone(),
            search_open: self.search_open,
            filters: self.filters.iter().cloned().collect(),
            lens: self.lens.clone().unwrap_or_default(),
        }
    }

    pub fn restore(&mut self, place: &Place) {
        self.scroll.clone_from(&place.scroll);
        self.term.clone_from(&place.search_term);
        self.search_open = place.search_open;
        self.search_generation = self.search_generation.wrapping_add(1);
        self.fields.reset("search", self.term.clone());
        self.filters = place.filters.iter().cloned().collect();
        self.lens = (!place.lens.is_empty()).then(|| place.lens.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::super::selector::{Handler, Sel};
    use super::*;

    #[test]
    fn selecting_up_to_the_limit_preserves_a_manual_pick_beyond_the_first_batch() {
        let mut ui = Ui::default();
        ui.select_mode(true);
        ui.list((0..=MAX_TARGETS).map(|i| i.to_string()));
        let last = MAX_TARGETS.to_string();
        assert_eq!(ui.pick_all_limit(), Some(MAX_TARGETS));
        assert!(!ui.set_picked(&last, true));
        assert!(ui.pick_all());
        assert_eq!(ui.picked_count(), MAX_TARGETS);
        assert!(ui.is_picked(&last));
        assert!(!ui.is_picked(&(MAX_TARGETS - 1).to_string()));
    }

    #[test]
    fn selecting_all_across_windows_keeps_manual_picks_at_the_limit() {
        let mut ui = Ui::default();
        ui.select_mode(true);
        let prior: Vec<_> = (0..MAX_TARGETS - 2).map(|i| format!("prior-{i}")).collect();
        ui.list(prior.clone());
        assert!(!ui.pick_all());
        ui.list_window(["a", "b", "c"].map(str::to_owned), prior.clone());
        assert!(!ui.set_picked("c", true));
        assert!(ui.pick_all());
        assert_eq!(ui.picked_count(), MAX_TARGETS);
        assert!(prior.iter().all(|id| ui.is_picked(id)));
        assert!(ui.is_picked("a") && ui.is_picked("c") && !ui.is_picked("b"));
        assert!(ui.set_picked("b", true));
        assert!(!ui.set_picked("c", true));
        assert!(!ui.set_picked("c", false));
        assert!(!ui.set_picked("b", true));
        assert_eq!(ui.picked_count(), MAX_TARGETS);
        ui.list(["a", "b", "c"].map(str::to_owned));
        assert!(!ui.pick_all());
        assert_eq!(ui.picked().collect::<Vec<_>>(), ["a", "b", "c"]);
    }

    #[test]
    fn a_private_search_stays_private_until_its_query_changes() {
        let mut ui = Ui::default();
        ui.set_term("travel");
        ui.search_private = true;
        ui.begin_search("travel");
        ui.select_mode(true);
        ui.restart_search();
        ui.begin_search("travel");
        ui.append_search_page(
            vec![Target {
                id: "a".to_owned(),
                ..Target::default()
            }],
            None,
        );
        let place = ui.place();
        ui.restore(&place);
        ui.set_term(" travel ");
        assert!(ui.search_private);
        let origin = ui.origin_for_chat("notes/note/a", &Default::default());
        assert!(origin.focused.is_empty() && origin.visible.is_empty());
        ui.set_term("holiday");
        assert!(!ui.search_private);
        assert!(ui.search_hits().is_empty());
        ui.search_private = true;
        ui.close_search();
        assert!(!ui.search_private);
    }

    #[test]
    fn chat_uses_the_detail_and_first_six_rows_from_the_scroll_anchor() {
        let mut ui = Ui::default();
        ui.list((0..12).map(|i| format!("note-{i}")));
        let mut sel = Sel::new();
        let anchor = sel.on("row/4", Handler::Open("notes/note/note-4".into()));
        ui.scrolled(Scroll {
            anchor,
            fraction_milli: 200,
        });
        let handlers = sel.finish().expect("valid row");
        let origin = ui.origin_for_chat("notes/note/current", &handlers);
        assert_eq!(origin.focused, "current");
        assert_eq!(
            origin.visible,
            (4..10).map(|i| format!("note-{i}")).collect::<Vec<_>>()
        );
        let locker = ui.origin_for_chat("locker/item/hidden", &handlers);
        assert!(locker.focused.is_empty() && locker.visible.is_empty());
    }
}
