//! Detached producers wait on a full queue. A consumer callback or a writer
//! holding the vault lock must never wait for the consumer to make space.
//! Changes request a redraw, so a whole-table notification covers all keys.

use std::collections::VecDeque;
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use centraid_api_proto::core_v1::{ChangeEvent, Event, HealthEvent, RecordKey, event};

/// How many events the queue holds before sync stalls.
pub const EVENT_QUEUE_CAP: usize = 1024;

/// What [`EventQueue::next`] returned.
#[derive(Debug, Clone, PartialEq)]
pub enum Next {
    /// An event.
    Event(Event),
    /// Compute the current notification set on the consuming thread.
    RefreshNotifications,
    /// The shell stopped draining even the responses produced during a stall.
    OutputOverflow,
    /// The timeout elapsed with nothing waiting. Not an error: a shell polls
    /// with a timeout so it can also check its own business.
    Timeout,
    /// The handle was closed. **Terminal**: a thread blocked in `next` is
    /// released with this, which is the whole reason `close` can be called from
    /// another thread at all.
    Closed,
}

struct State {
    queue: VecDeque<Event>,
    closed: bool,
    /// Set while the queue is at its cap, so the producer knows to stall and
    /// the health event is emitted exactly once per stall rather than per push.
    stalled: bool,
    /// A stall the shell has not been told about yet.
    ///
    /// Set when the stall happened with no free slot AND no waiting health
    /// event to replace, which is the ordinary case: the queue is full of
    /// change events, and a change event must never be dropped to make room.
    /// So the report WAITS for the first slot a drain frees. Without this flag
    /// the shell learns a stall ended without ever learning it began, which is
    /// the one health report it actually needs.
    stall_unreported: bool,
    pending: VecDeque<Event>,
    output_overflow: bool,
    notify_after: Option<usize>,
    announced: usize,
}

/// The queue itself. Shared between the producer (sync, the applier) and the
/// consumer (the shell's event thread).
pub struct EventQueue {
    state: Mutex<State>,
    /// One condition variable for both directions. Two would be tidier and
    /// would also be two things that can be signalled wrongly; the queue's
    /// state tells a woken thread which case it is in.
    signal: Condvar,
}

impl Default for EventQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl EventQueue {
    #[must_use]
    pub fn new() -> Self {
        Self {
            state: Mutex::new(State {
                queue: VecDeque::new(),
                closed: false,
                stalled: false,
                stall_unreported: false,
                pending: VecDeque::new(),
                output_overflow: false,
                notify_after: None,
                announced: 0,
            }),
            signal: Condvar::new(),
        }
    }

    /// Offer an event. Returns `false` when the queue is full — which is the
    /// **stall**, not a drop: the caller must stop producing and try again.
    ///
    /// A change event coalesces into a waiting one for the same table rather
    /// than taking a slot.
    pub fn push(&self, event: Event) -> bool {
        let mut state = self.lock();
        if state.closed {
            return false;
        }
        if let Some(event::Kind::Change(change)) = &event.kind
            && coalesce_into(state.unannounced(), change)
        {
            // Coalesced: no slot taken, and the consumer already has a wake
            // pending for the event it merged into.
            self.signal.notify_all();
            return true;
        }
        if state.queue.len() >= EVENT_QUEUE_CAP {
            self.stall(&mut state);
            return false;
        }
        state.queue.push_back(event);
        self.signal.notify_all();
        true
    }

    fn stall(&self, state: &mut State) {
        if !state.stalled {
            state.stalled = true;
            let health = health_event(state, true);
            // A HEALTH EVENT IS A SAMPLE and the newest is the true one, so
            // a waiting one may be replaced. A CHANGE EVENT IS A SET nobody
            // else will resend, so it may not. When the queue holds only
            // change events the report waits for the first freed slot.
            if let Some(index) = state
                .queue
                .iter()
                .rposition(|waiting| matches!(waiting.kind, Some(event::Kind::Health(_))))
            {
                state.queue[index] = health;
            } else {
                state.stall_unreported = true;
            }
            self.signal.notify_all();
        }
    }

    pub fn shelf_changed(&self) {
        self.invalidate(crate::vaults::SHELF_TABLE);
    }

    pub(crate) fn invalidate(&self, table: &str) {
        self.respond(change_event(table));
    }

    pub(crate) fn wake(&self) {
        self.respond(wake_event());
    }

    // The scheduler advances its cancellation ledger on refresh. Defer the
    // refresh itself until delivery, after events already in the queue.
    pub(crate) fn refresh_notifications(&self) {
        let mut state = self.lock();
        if !state.closed && state.notify_after.is_none() {
            state.notify_after = Some(state.queue.len());
            self.signal.notify_all();
        }
    }

    // A callback can produce a view and an effect while another producer
    // takes its freed slot. It cannot wait on its own consumer. Keep replies
    // in order and surface exhaustion instead of silently losing an effect.
    pub(crate) fn respond(&self, event: Event) {
        self.admit(&mut self.lock(), event);
    }

    fn admit(&self, state: &mut State, event: Event) {
        if state.closed {
            return;
        }
        match &event.kind {
            Some(event::Kind::Change(change))
                if coalesce_into(state.unannounced(), change)
                    || coalesce_into(state.pending.iter_mut(), change) =>
            {
                return;
            }
            Some(event::Kind::Wake(_))
                if state
                    .queue
                    .iter()
                    .chain(&state.pending)
                    .any(|e| matches!(e.kind, Some(event::Kind::Wake(_)))) =>
            {
                return;
            }
            _ => {}
        }
        if state.queue.len() < EVENT_QUEUE_CAP {
            state.queue.push_back(event);
        } else {
            self.stall(state);
            if merge_token(state.pending.back_mut(), &event) {
                return;
            }
            if state.pending.len() == EVENT_QUEUE_CAP {
                state.output_overflow = true;
            } else {
                state.pending.push_back(event);
            }
        }
        self.signal.notify_all();
    }

    // Only detached producers may wait here. Release the turn before the
    // consumer can see its answer and submit a follow-up.
    pub(crate) fn publish_when_ready(&self, event: Event, on_publish: impl FnOnce()) {
        let mut state = self.lock();
        if !state.closed && state.queue.len() == EVENT_QUEUE_CAP {
            self.stall(&mut state);
            state = self
                .signal
                .wait_while(state, |state| {
                    !state.closed && state.queue.len() == EVENT_QUEUE_CAP
                })
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        if !state.closed {
            on_publish();
            state.queue.push_back(event);
            self.signal.notify_all();
        }
    }

    #[cfg(test)]
    pub(crate) fn wait_for_stall(&self) {
        drop(
            self.signal
                .wait_while(self.lock(), |state| !state.stalled && !state.closed)
                .expect("stall signalled"),
        );
    }

    /// Take the next event, waiting up to `timeout`.
    pub fn next(&self, timeout: Duration) -> Next {
        self.take(&mut self.lock_until_ready(timeout))
    }

    /// Like [`Self::next`], and the tables to tell the screens about: the first
    /// change of a run names the whole run, the rest of the run names none.
    pub(crate) fn next_announcing(&self, timeout: Duration) -> (Next, Vec<String>) {
        let mut state = self.lock_until_ready(timeout);
        let announced = state.announced > 0;
        let next = self.take(&mut state);
        let mut tables = Vec::new();
        if !announced
            && let Next::Event(Event {
                kind: Some(event::Kind::Change(first)),
            }) = &next
        {
            tables.push(first.table.clone());
            tables.extend(state.queue.iter().map_while(|event| match &event.kind {
                Some(event::Kind::Change(change)) => Some(change.table.clone()),
                _ => None,
            }));
            state.announced = tables.len() - 1;
        }
        (next, tables)
    }

    fn lock_until_ready(&self, timeout: Duration) -> std::sync::MutexGuard<'_, State> {
        let mut state = self.lock();
        let started = std::time::Instant::now();
        while !(state.output_overflow
            || state.notify_after == Some(0)
            || !state.queue.is_empty()
            || state.closed)
        {
            let remaining = timeout.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                break;
            }
            let (guard, _) = self
                .signal
                .wait_timeout(state, remaining)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state = guard;
        }
        state
    }

    fn take(&self, state: &mut State) -> Next {
        if std::mem::take(&mut state.output_overflow) {
            return Next::OutputOverflow;
        }
        if state.notify_after == Some(0) {
            state.notify_after = None;
            return Next::RefreshNotifications;
        }
        if let Some(event) = state.queue.pop_front() {
            state.announced = state.announced.saturating_sub(1);
            if let Some(remaining) = &mut state.notify_after {
                *remaining -= 1;
            }
            // A slot just opened. Two reports may be owed, in this order:
            // the stall the shell was never told about, then the resume.
            if state.stall_unreported {
                state.stall_unreported = false;
                let health = health_event(state, true);
                state.queue.push_back(health);
            }
            if state.queue.len() < EVENT_QUEUE_CAP
                && let Some(response) = state.pending.pop_front()
            {
                state.queue.push_back(response);
            }
            if state.stalled && state.queue.len() < EVENT_QUEUE_CAP {
                // The producer may resume, and the shell is told the stall
                // is over — `stalled: false` is as much a fact as `true`.
                state.stalled = false;
                let health = health_event(state, false);
                state.queue.push_back(health);
            }
            self.signal.notify_all();
            return Next::Event(event);
        }
        // Closed is checked AFTER the queue: a close does not discard
        // events already accepted, it only stops new ones.
        if state.closed {
            return Next::Closed;
        }
        Next::Timeout
    }

    /// Close the queue: every waiter is released with [`Next::Closed`] once the
    /// events already accepted have been handed out.
    pub fn close(&self) {
        let mut state = self.lock();
        state.closed = true;
        self.signal.notify_all();
    }

    /// Whether the queue is closed.
    pub fn is_closed(&self) -> bool {
        self.lock().closed
    }

    /// How many events are waiting.
    pub fn depth(&self) -> usize {
        self.lock().queue.len()
    }

    /// Whether sync is currently stalled.
    pub fn is_stalled(&self) -> bool {
        self.lock().stalled
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        // A poisoned queue is recoverable: the invariant is "the deque holds
        // events", and a panic in a consumer cannot break that. Refusing to
        // serve events because somebody else panicked would turn one bug into
        // a dead product.
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Commits invalidate whole tables because SQLite's update hook supplies
/// rowids, which need not be the primary keys that screens watch.
pub struct ChangeFeed {
    queue: std::sync::Arc<EventQueue>,
}

const ASSET_TABLE: &str = "photo";

impl ChangeFeed {
    #[must_use]
    pub const fn new(queue: std::sync::Arc<EventQueue>) -> Self {
        Self { queue }
    }

    pub fn tables_changed(&self, tables: &[String]) {
        let mut state = self.queue.lock();
        for table in tables {
            self.queue.admit(&mut state, change_event(table));
        }
    }

    /// A commit changed these tables of the vault, so what the backup still owes moved with them.
    pub(crate) fn committed(&self, tables: &[String]) {
        let mut state = self.queue.lock();
        for table in tables {
            self.queue.admit(&mut state, change_event(table));
        }
        if !tables.is_empty() {
            self.queue
                .admit(&mut state, change_event(crate::phone::backup_reads::TABLE));
        }
    }

    /// The photographs need redrawing even when their rows did not change.
    pub fn blobs_arrived(&self, asset_ids: &[String]) {
        if asset_ids.is_empty() {
            return;
        }
        if asset_ids.len() > EVENT_QUEUE_CAP {
            self.queue.invalidate(ASSET_TABLE);
            return;
        }
        self.queue.respond(Event {
            kind: Some(event::Kind::Change(ChangeEvent {
                table: ASSET_TABLE.to_owned(),
                pk_set: asset_ids
                    .iter()
                    .map(|asset_id| RecordKey {
                        values: vec![centraid_api_proto::core_v1::Value {
                            kind: Some(centraid_api_proto::core_v1::value::Kind::Text(
                                asset_id.clone(),
                            )),
                        }],
                    })
                    .collect(),
            })),
        });
    }
}

// A slow reader can receive adjacent fragments of the same answer together.
// Keep both the number of replies and the size of a merged fragment bounded.
fn merge_token(previous: Option<&mut Event>, incoming: &Event) -> bool {
    use centraid_api_proto::core_v1::assist_event::Kind::Token;
    let Some(event::Kind::Assist(next)) = &incoming.kind else {
        return false;
    };
    let Some(event::Kind::Assist(last)) = previous.and_then(|e| e.kind.as_mut()) else {
        return false;
    };
    if (last.session_id, last.turn_id) != (next.session_id, next.turn_id) {
        return false;
    }
    let (Some(Token(a)), Some(Token(b))) = (&mut last.kind, &next.kind) else {
        return false;
    };
    if a.text.len().saturating_add(b.text.len()) > 4096 {
        return false;
    }
    a.text.push_str(&b.text);
    true
}

fn change_event(table: &str) -> Event {
    Event {
        kind: Some(event::Kind::Change(ChangeEvent {
            table: table.to_owned(),
            pk_set: Vec::new(),
        })),
    }
}

impl State {
    fn unannounced(&mut self) -> impl Iterator<Item = &mut Event> {
        self.queue.iter_mut().skip(self.announced)
    }
}

fn wake_event() -> Event {
    Event {
        kind: Some(event::Kind::Wake(
            centraid_api_proto::core_v1::ScreenWake {},
        )),
    }
}

fn health_event(state: &State, stalled: bool) -> Event {
    Event {
        kind: Some(event::Kind::Health(HealthEvent {
            queue_depth: u32::try_from(state.queue.len()).unwrap_or(u32::MAX),
            capacity: u32::try_from(EVENT_QUEUE_CAP).unwrap_or(u32::MAX),
            stalled,
        })),
    }
}

/// Merge `change` into a waiting change event for the same table, if there is
/// one. Returns whether it was merged.
fn coalesce_into<'a>(queue: impl Iterator<Item = &'a mut Event>, change: &ChangeEvent) -> bool {
    for waiting in queue {
        let Some(event::Kind::Change(existing)) = &mut waiting.kind else {
            continue;
        };
        if existing.table != change.table {
            continue;
        }
        // An empty set invalidates the whole table. It must dominate keyed
        // invalidations in either arrival order, rather than becoming a
        // narrower redraw when a later blob lands.
        if existing.pk_set.is_empty() || change.pk_set.is_empty() {
            existing.pk_set.clear();
            return true;
        }
        for key in &change.pk_set {
            if !existing.pk_set.iter().any(|seen| same_key(seen, key)) {
                if existing.pk_set.len() >= EVENT_QUEUE_CAP {
                    existing.pk_set.clear();
                    break;
                }
                existing.pk_set.push(key.clone());
            }
        }
        return true;
    }
    false
}

fn same_key(left: &RecordKey, right: &RecordKey) -> bool {
    left.values.len() == right.values.len()
        && left
            .values
            .iter()
            .zip(&right.values)
            .all(|(one, two)| one.kind == two.kind)
}

#[cfg(test)]
mod tests {
    use super::*;
    use centraid_api_proto::core_v1::{Value, value};

    fn key(text: &str) -> RecordKey {
        RecordKey {
            values: vec![Value {
                kind: Some(value::Kind::Text(text.to_owned())),
            }],
        }
    }

    fn change(table: &str, keys: &[&str]) -> Event {
        Event {
            kind: Some(event::Kind::Change(ChangeEvent {
                table: table.to_owned(),
                pk_set: keys.iter().map(|text| key(text)).collect(),
            })),
        }
    }

    fn health(stalled: bool) -> Event {
        Event {
            kind: Some(event::Kind::Health(HealthEvent {
                queue_depth: 0,
                capacity: EVENT_QUEUE_CAP as u32,
                stalled,
            })),
        }
    }

    #[test]
    fn one_commit_is_announced_once_and_every_table_is_still_delivered() {
        let queue = std::sync::Arc::new(EventQueue::new());
        let feed = ChangeFeed::new(std::sync::Arc::clone(&queue));
        let commit = ["entity", "person", "source"].map(str::to_owned);
        feed.tables_changed(&commit);
        queue.wake();
        feed.tables_changed(&["photo".to_owned()]);
        let mut announced = Vec::new();
        let mut delivered = 0;
        loop {
            let (next, tables) = queue.next_announcing(Duration::ZERO);
            if next == Next::Timeout {
                break;
            }
            delivered += 1;
            if delivered == 1 {
                feed.tables_changed(&["source".to_owned()]);
            }
            if !tables.is_empty() {
                announced.push(tables);
            }
        }
        assert_eq!(delivered, 6);
        assert_eq!(
            announced,
            [
                commit.to_vec(),
                vec!["photo".to_owned(), "source".to_owned()]
            ]
        );
    }

    #[test]
    fn an_event_offered_is_an_event_returned() {
        let queue = EventQueue::new();
        assert!(queue.push(change("note", &["n1"])));
        assert_eq!(
            queue.next(Duration::from_millis(10)),
            Next::Event(change("note", &["n1"]))
        );
    }

    /// Files landing move a screen (#1025 S7, D-1025-S7-20): a landed byte is a
    /// change on `photo` carrying the PHOTOGRAPH ids, and an empty landing is
    /// nothing. This pins what the Kotlin grid's `PendingWriteSpec` asserted
    /// from the other side before the grid moved to Rust.
    #[test]
    fn bytes_landing_are_a_change_on_the_photographs_that_own_them() {
        let queue = std::sync::Arc::new(EventQueue::new());
        let feed = ChangeFeed::new(std::sync::Arc::clone(&queue));
        feed.blobs_arrived(&[]);
        assert_eq!(queue.depth(), 0, "an empty landing is not an event");
        feed.blobs_arrived(&["a-1".to_owned(), "a-2".to_owned()]);
        assert_eq!(
            queue.next(Duration::from_millis(10)),
            Next::Event(change("photo", &["a-1", "a-2"]))
        );
    }

    #[test]
    fn a_timeout_with_nothing_waiting_is_not_an_error() {
        let queue = EventQueue::new();
        assert_eq!(queue.next(Duration::from_millis(1)), Next::Timeout);
    }

    #[test]
    fn two_changes_to_one_table_coalesce_into_one_redraw() {
        let queue = EventQueue::new();
        queue.push(change("note", &["n1"]));
        queue.push(change("note", &["n2"]));
        assert_eq!(queue.depth(), 1, "one slot, two keys");
        let Next::Event(Event {
            kind: Some(event::Kind::Change(merged)),
        }) = queue.next(Duration::from_millis(10))
        else {
            panic!("a change event comes back");
        };
        assert_eq!(merged.pk_set.len(), 2);
    }

    #[test]
    fn the_same_key_twice_is_one_key() {
        let queue = EventQueue::new();
        queue.push(change("note", &["n1"]));
        queue.push(change("note", &["n1"]));
        let Next::Event(Event {
            kind: Some(event::Kind::Change(merged)),
        }) = queue.next(Duration::from_millis(10))
        else {
            panic!("a change event");
        };
        assert_eq!(merged.pk_set.len(), 1);
    }

    #[test]
    fn a_whole_table_change_dominates_keys_in_either_arrival_order() {
        for keyed_first in [false, true] {
            let queue = EventQueue::new();
            let keyed = change("photo", &["p1"]);
            let whole_table = change("photo", &[]);
            let (first, second) = if keyed_first {
                (keyed, whole_table)
            } else {
                (whole_table, keyed)
            };
            assert!(queue.push(first));
            assert!(queue.push(second));
            assert_eq!(queue.depth(), 1);
            assert_eq!(
                queue.next(Duration::from_millis(10)),
                Next::Event(change("photo", &[]))
            );
        }
    }

    #[test]
    fn changes_to_different_tables_do_not_coalesce() {
        let queue = EventQueue::new();
        queue.push(change("note", &["n1"]));
        queue.push(change("party", &["p1"]));
        assert_eq!(queue.depth(), 2);
    }

    /// THE STALL. The queue refuses the push; it does not drop anything.
    #[test]
    fn a_full_queue_stalls_the_producer_and_drops_nothing() {
        let queue = EventQueue::new();
        // One event per table, so nothing coalesces.
        for index in 0..EVENT_QUEUE_CAP {
            assert!(
                queue.push(change(&format!("t{index}"), &["k"])),
                "slot {index} was refused early"
            );
        }
        assert_eq!(queue.depth(), EVENT_QUEUE_CAP);
        assert!(
            !queue.push(change("one-too-many", &["k"])),
            "the push is REFUSED, which is the stall"
        );
        assert!(queue.is_stalled());
        // And nothing was lost: every one of the accepted events is still
        // there, and the refused one was never accepted so nobody believes it
        // was delivered.
        assert_eq!(queue.depth(), EVENT_QUEUE_CAP);
    }

    #[test]
    fn a_stalled_queue_keeps_one_shelf_refresh_and_releases_detached_producers() {
        for close in [false, true] {
            let queue = EventQueue::new();
            for _ in 0..EVENT_QUEUE_CAP {
                assert!(queue.push(Event::default()));
            }
            std::thread::scope(|scope| {
                let producer = scope.spawn(|| {
                    let mut published = false;
                    queue.publish_when_ready(change("terminal", &[]), || published = true);
                    published
                });
                queue.wait_for_stall();
                for _ in 0..EVENT_QUEUE_CAP {
                    queue.shelf_changed();
                }
                assert_eq!(queue.depth(), EVENT_QUEUE_CAP);
                if close {
                    queue.close();
                } else {
                    for _ in 0..EVENT_QUEUE_CAP {
                        assert_eq!(queue.next(Duration::ZERO), Next::Event(Event::default()));
                    }
                }
                assert_eq!(producer.join().expect("producer finished"), !close);
            });
            let mut changes = Vec::new();
            while let Next::Event(event) = queue.next(Duration::ZERO) {
                if let Some(event::Kind::Change(change)) = event.kind {
                    changes.push(change.table);
                }
            }
            let mut expected = vec![crate::vaults::SHELF_TABLE];
            if !close {
                expected.push("terminal");
            }
            assert_eq!(changes, expected);
        }
    }

    #[test]
    fn a_stall_defers_one_refresh_per_source_and_drains_before_close() {
        let queue = EventQueue::new();
        for _ in 0..EVENT_QUEUE_CAP {
            assert!(queue.push(Event::default()));
        }
        for _ in 0..EVENT_QUEUE_CAP {
            queue.invalidate("widget.snapshots");
            queue.wake();
            queue.refresh_notifications();
        }
        queue.respond(change("first response", &[]));
        queue.respond(change("second response", &[]));
        queue.close();
        for _ in 0..EVENT_QUEUE_CAP {
            assert_eq!(queue.next(Duration::ZERO), Next::Event(Event::default()));
        }
        assert_eq!(queue.next(Duration::ZERO), Next::RefreshNotifications);
        let mut signals = Vec::new();
        loop {
            match queue.next(Duration::ZERO) {
                Next::Closed => break,
                Next::Event(Event {
                    kind: Some(event::Kind::Health(_)),
                }) => {}
                Next::Event(event) => signals.push(event),
                other => panic!("unexpected drain outcome {other:?}"),
            }
        }
        assert_eq!(
            signals,
            [
                change("widget.snapshots", &[]),
                wake_event(),
                change("first response", &[]),
                change("second response", &[])
            ]
        );
    }

    #[test]
    fn a_stalled_commit_never_waits_for_a_reader_that_needs_the_vault() {
        let queue = std::sync::Arc::new(EventQueue::new());
        let feed = ChangeFeed::new(queue.clone());
        for _ in 0..EVENT_QUEUE_CAP {
            assert!(queue.push(Event::default()));
        }
        feed.blobs_arrived(&["a".to_owned()]);
        feed.tables_changed(&["photo".to_owned()]);
        queue.wake();
        queue.respond(change("reply", &[]));
        for _ in 0..EVENT_QUEUE_CAP {
            queue.wake();
            assert_eq!(queue.next(Duration::ZERO), Next::Event(Event::default()));
        }
        assert!(matches!(
            queue.next(Duration::ZERO),
            Next::Event(Event {
                kind: Some(event::Kind::Health(_))
            })
        ));
        for expected in [change("photo", &[]), wake_event(), change("reply", &[])] {
            assert_eq!(queue.next(Duration::ZERO), Next::Event(expected));
        }
        assert!(!queue.is_stalled());
    }

    #[test]
    fn a_stall_replaces_a_waiting_health_event_rather_than_a_change_event() {
        let queue = EventQueue::new();
        queue.push(health(false));
        for index in 0..(EVENT_QUEUE_CAP - 1) {
            queue.push(change(&format!("t{index}"), &["k"]));
        }
        assert!(!queue.push(change("one-too-many", &["k"])));
        // The health event at the head is now the STALLED one, and every change
        // event behind it survived.
        let Next::Event(Event {
            kind: Some(event::Kind::Health(reported)),
        }) = queue.next(Duration::from_millis(10))
        else {
            panic!("the head is the health event");
        };
        assert!(reported.stalled);
        assert_eq!(reported.capacity, EVENT_QUEUE_CAP as u32);
    }

    /// ONE DRAIN IS NOT ENOUGH when the freed slot is taken by the deferred
    /// stall report — the queue is at its cap again and the stall is still on,
    /// which is the truth. It takes a second drain to clear.
    #[test]
    fn a_stall_clears_only_once_the_queue_is_genuinely_below_its_cap() {
        let queue = EventQueue::new();
        for index in 0..EVENT_QUEUE_CAP {
            queue.push(change(&format!("t{index}"), &["k"]));
        }
        assert!(!queue.push(change("over", &["k"])));
        assert!(queue.is_stalled());

        let _ = queue.next(Duration::from_millis(10));
        assert!(
            queue.is_stalled(),
            "the freed slot went to the stall report, so the queue is full again"
        );
        let _ = queue.next(Duration::from_millis(10));
        assert!(!queue.is_stalled());
    }

    /// A QUEUE FULL OF CHANGE EVENTS still reports its stall — later, on the
    /// first slot a drain frees. Dropping a change event to make room for the
    /// report would be the cure being the disease.
    #[test]
    fn a_stall_with_no_health_slot_is_reported_on_the_next_drain() {
        let queue = EventQueue::new();
        for index in 0..EVENT_QUEUE_CAP {
            queue.push(change(&format!("t{index}"), &["k"]));
        }
        assert!(!queue.push(change("over", &["k"])));
        assert!(queue.is_stalled());

        // The first drain frees a slot; the deferred stall report takes it.
        let first = queue.next(Duration::from_millis(10));
        assert!(
            matches!(
                first,
                Next::Event(Event {
                    kind: Some(event::Kind::Change(_))
                })
            ),
            "the change event the queue already accepted comes out first"
        );
        let mut saw_stall = false;
        let mut saw_resume = false;
        while let Next::Event(event) = queue.next(Duration::from_millis(1)) {
            if let Some(event::Kind::Health(reported)) = event.kind {
                if reported.stalled {
                    saw_stall = true;
                } else {
                    saw_resume = true;
                }
            }
        }
        assert!(saw_stall, "the shell was never told the stall BEGAN");
        assert!(saw_resume, "the shell was never told the stall ENDED");
    }

    /// CLOSE UNBLOCKS A WAITER. This is what makes `close` callable from
    /// another thread while the event thread is parked.
    #[test]
    fn close_releases_a_thread_blocked_in_next() {
        let queue = std::sync::Arc::new(EventQueue::new());
        let waiter = std::sync::Arc::clone(&queue);
        let handle = std::thread::spawn(move || waiter.next(Duration::from_secs(30)));
        // Give the waiter time to park. A sleep is the honest tool here: the
        // alternative is another condvar to synchronise the test with the thing
        // under test, which would be testing the test.
        std::thread::sleep(Duration::from_millis(50));
        queue.close();
        assert_eq!(handle.join().expect("the waiter returns"), Next::Closed);
    }

    #[test]
    fn a_close_hands_out_the_events_it_already_accepted_first() {
        let queue = EventQueue::new();
        queue.push(change("note", &["n1"]));
        queue.close();
        // The event first, THEN the close. A close is not a discard.
        assert!(matches!(
            queue.next(Duration::from_millis(10)),
            Next::Event(_)
        ));
        assert_eq!(queue.next(Duration::from_millis(10)), Next::Closed);
    }

    #[test]
    fn a_closed_queue_accepts_nothing_new() {
        let queue = EventQueue::new();
        queue.close();
        assert!(!queue.push(change("note", &["n1"])));
        assert!(queue.is_closed());
    }
}
