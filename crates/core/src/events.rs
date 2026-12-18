//! The bounded event queue: coalesce, stall, never drop.
//!
//! ## Why bounded, and why nothing is dropped
//!
//! An unbounded queue is a memory leak with a nice name: a shell that stops
//! draining (backgrounded, wedged, mid-migration) makes the core grow until the
//! OS kills it, and on a phone that is the *product* being killed. So the queue
//! is bounded.
//!
//! But a bounded queue that drops is worse than either. A dropped change event
//! is a screen that stays wrong until something else happens to touch the same
//! row, which may be never. So when the queue fills, **sync stalls**: the
//! producer waits, and a [`HealthEvent`] with `stalled: true` tells the shell
//! why it is not catching up. Slow is a state a member can be told about;
//! wrong is not.
//!
//! ## Coalescing is lossless
//!
//! Two changes to the same `(table, pk)` are one redraw, so while a change
//! event waits its `pk_set` absorbs later keys for the same table. Nothing is
//! lost, because a change event never carried the *values* — it carries the
//! keys a screen re-reads. That is what makes coalescing safe here and not
//! safe for, say, a health event, which is a sample rather than a set.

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
    shelf_pending: bool,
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
                shelf_pending: false,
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
            && coalesce_into(&mut state.queue, change)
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
                .position(|waiting| matches!(waiting.kind, Some(event::Kind::Health(_))))
            {
                state.queue[index] = health;
            } else {
                state.stall_unreported = true;
            }
            self.signal.notify_all();
        }
    }

    // The shelf can announce from the consumer's own call. One pending redraw covers
    // every change until the shell can read holdings again.
    pub fn shelf_changed(&self) {
        let mut state = self.lock();
        if state.closed || state.shelf_pending {
            return;
        }
        let change = shelf_change();
        if coalesce_into(&mut state.queue, &change) {
            return;
        }
        if state.queue.len() == EVENT_QUEUE_CAP {
            state.shelf_pending = true;
            self.stall(&mut state);
        } else {
            state.queue.push_back(Event {
                kind: Some(event::Kind::Change(change)),
            });
            self.signal.notify_all();
        }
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

    /// Take the next event, waiting up to `timeout`.
    pub fn next(&self, timeout: Duration) -> Next {
        let mut state = self.lock();
        let deadline = std::time::Instant::now() + timeout;
        loop {
            if let Some(event) = state.queue.pop_front() {
                // A slot just opened. Two reports may be owed, in this order:
                // the stall the shell was never told about, then the resume.
                if state.stall_unreported {
                    state.stall_unreported = false;
                    let health = health_event(&state, true);
                    state.queue.push_back(health);
                }
                if state.shelf_pending && state.queue.len() < EVENT_QUEUE_CAP {
                    state.shelf_pending = false;
                    state.queue.push_back(Event {
                        kind: Some(event::Kind::Change(shelf_change())),
                    });
                }
                if state.stalled && state.queue.len() < EVENT_QUEUE_CAP {
                    // The producer may resume, and the shell is told the stall
                    // is over — `stalled: false` is as much a fact as `true`.
                    state.stalled = false;
                    let health = health_event(&state, false);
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
            let now = std::time::Instant::now();
            if now >= deadline {
                return Next::Timeout;
            }
            let (guard, _) = self
                .signal
                .wait_timeout(state, deadline - now)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state = guard;
        }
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

/// THE QUEUE'S PRODUCER (#1025 S5).
///
/// `EventQueue` was built, bounded, coalescing and fully tested — and until
/// this type existed **nothing in the repository ever pushed a change event**.
/// `Handle::next_event` drained a queue only the tests ever filled, so a shell
/// that waited for a row to arrive waited forever.
///
/// **THE SEAM IS GONE AND THE PRODUCER IS NOT (#1029 §1).** This used to
/// implement `centraid_seat::sync::ChangeSink`, a trait `crates/seat` declared
/// because the applied rows were the applier's and `crates/seat` could not
/// depend on `crates/core`. With the seat plane deleted the trait had one
/// implementor — this one — and every `dyn ChangeSink` call site went with the
/// applier, so the three methods are inherent here rather than a trait moved
/// into this crate to abstract over nothing.
///
/// What feeds it now is the vault's own `update_hook` inside the commit guard
/// (#1029 §1, W2-2): the hook knows exactly which `(table, primary key)` moved
/// and in which commit, which is the same fact the applier used to hand over.
pub struct ChangeFeed {
    queue: std::sync::Arc<EventQueue>,
}

/// The table a grid re-reads when a photograph's bytes land (#1025,
/// D-1025-S7-20).
///
/// `photo` and not the blob, and that is the whole reason
/// `BytesArrived` is gone: a grid is keyed by PHOTO id, so an event carrying
/// content ids matched nothing it was showing and the shell had to answer it
/// with "re-read everything" in an event kind of its own.
/// The caller does the hash-to-asset join before it gets here, so what arrives
/// are ids the screens already compare against.
const ASSET_TABLE: &str = "photo";

/// How long a stalled producer waits before offering the same page again.
///
/// Small, because the stall ends the moment the shell drains one slot and the
/// pass is holding a window it does not own. Not zero: a spin would burn the
/// very phone battery the bounded queue exists to protect.
const STALL_RETRY: Duration = Duration::from_millis(20);

impl ChangeFeed {
    #[must_use]
    pub const fn new(queue: std::sync::Arc<EventQueue>) -> Self {
        Self { queue }
    }

    /// Offer an event until the queue takes it, or until the queue is closed.
    ///
    /// **THIS IS THE STALL, and it is the whole point of the bound.** A refused
    /// push means the shell is not draining; the producer waits rather than
    /// dropping, because a dropped change event is a screen that stays wrong
    /// until something else happens to touch the same row, which may be never.
    /// The queue has already told the shell why, with `stalled: true`.
    ///
    /// A CLOSED QUEUE ENDS IT rather than blocking forever: a core being closed
    /// under a running pass is ordinary — it is what `centraid_close` does —
    /// and the rows are durable either way.
    fn offer(&self, event: Event) {
        while !self.queue.push(event.clone()) {
            if self.queue.is_closed() {
                return;
            }
            std::thread::sleep(STALL_RETRY);
        }
    }

    /// THE TABLES A COMMIT TOUCHED, AS CHANGE EVENTS (#1029 §1).
    ///
    /// One event per table, in the order the guard reports them. The queue
    /// coalesces per table anyway, so a push per table is the natural grain.
    ///
    /// **`pk_set` IS EMPTY, AND THAT IS THE HONEST ANSWER.** The old producer
    /// was the seat applier, which held the page it had just applied and so
    /// knew every `(table, primary key)` it moved. What replaces it is a
    /// rusqlite `update_hook`, and the hook is handed a ROWID — not the
    /// declared primary key — so naming the keys would mean a read per changed
    /// row, inside the commit, to translate one into the other. An empty
    /// `pk_set` reads as "re-read this table", which is what a screen does
    /// with a key set it did not recognise anyway.
    ///
    /// **AND THERE IS NO COMMIT POSITION TO CARRY** (#1029 W5, hand-off 4).
    /// `ChangeEvent.commit_seq` was written as a literal zero from here, for
    /// every change in the vault's life, because the hook knows the tables and
    /// no position at all. The field is deleted; see `change.proto`.
    pub fn tables_changed(&self, tables: &[String]) {
        for table in tables {
            self.offer(Event {
                kind: Some(event::Kind::Change(ChangeEvent {
                    table: table.clone(),
                    pk_set: Vec::new(),
                })),
            });
        }
    }

    // `rows_applied` STOOD HERE, AND IT LEFT WITH `commit_seq` (#1029 W5,
    // hand-off 4). It took `(table, primary key)` per changed row plus the
    // commit they landed in, and its caller was the SEAT APPLIER — the thing
    // that held the page it had just applied and so knew both. #1029 §1 deletes
    // the applier, and the method has had no caller since; what replaced it is
    // [`Self::tables_changed`], fed by a rusqlite `update_hook` that is handed
    // a ROWID rather than a declared primary key and no commit position at all.
    //
    // It is deleted rather than kept for a future caller because the shape is
    // the thing that is wrong: a producer that could fill it would have to be
    // inside the commit, translating rowids into keys with a read per changed
    // row, and that is the cost `tables_changed`'s own header refuses.

    /// BYTES LANDED FOR THESE ASSET ROWS (#1025 S7, D-1025-S7-20).
    ///
    /// The half a member sees: photographs arrived on a device and **nothing
    /// on the screen moved**, because no ROW changed and a change event is
    /// what a screen listens for. A grid drew "not on this device yet" over
    /// files that were on the device, until something else happened to make it
    /// re-read.
    ///
    /// Its own method rather than one shared with row changes: a blob arriving
    /// is not a commit and clears no overlay.
    pub fn blobs_arrived(&self, asset_ids: &[String]) {
        // THE SAME `ChangeEvent`, AND ONE OF THEM (#1025 S5/S7). A screen's
        // question is "do I need to re-read?", and for a thumbnail that has
        // just landed the answer is the same as for a row that has just
        // changed — so this is not a new event kind for a shell to learn, and
        // the queue's per-table coalescing makes a window that completed
        // nineteen files ONE redraw rather than nineteen.
        //
        // NO COMMIT POSITION RIDES ALONG, and there is no longer a field for
        // one (#1029 W5): bytes arriving is not a commit, it settles no intent
        // and clears no overlay. That is the argument that made this its own
        // method rather than a `rows_applied` with an invented number, and
        // deleting `ChangeEvent.commit_seq` settles it for every producer.
        if asset_ids.is_empty() {
            return;
        }
        self.offer(Event {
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

fn shelf_change() -> ChangeEvent {
    ChangeEvent {
        table: crate::vaults::SHELF_TABLE.to_owned(),
        pk_set: Vec::new(),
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
fn coalesce_into(queue: &mut VecDeque<Event>, change: &ChangeEvent) -> bool {
    for waiting in queue.iter_mut() {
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
                drop(
                    queue
                        .signal
                        .wait_while(queue.lock(), |s| !s.stalled)
                        .expect("stall signalled"),
                );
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
