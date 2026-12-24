//! The conductor, driven the way the service drives it: scripted answers, a
//! fake clock. Ports `ShelfDrainSpec`, `DrainPassSpec` (the pass part) and the
//! scheduling specs of the KMP shell.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use centraid_api_proto::core_v1 as wire;

use super::conditions::{Link, Reason};
use super::conductor::*;
use super::rule::{Rules, TransferRule};

fn need(byte: u8) -> wire::NeedBytes {
    wire::NeedBytes {
        content_hash: vec![byte; 32],
        os_ref: format!("L/{byte}"),
        media_type: "image/heic".to_owned(),
        size: 7,
        ..Default::default()
    }
}

fn empty() -> Drained {
    Drained::Response(wire::DrainResponse {
        stopped: wire::DrainStop::Empty as i32,
        acked_at_ms: Some(1),
        ..Default::default()
    })
}

fn with_needs(needs: Vec<wire::NeedBytes>, confirmed: u32) -> Drained {
    Drained::Response(wire::DrainResponse {
        stopped: wire::DrainStop::Empty as i32,
        acked_at_ms: Some(1),
        need_bytes: needs,
        confirmed_parts: confirmed,
        ..Default::default()
    })
}

fn held(id: &str, drainable: bool) -> Held {
    Held {
        vault_id: id.to_owned(),
        drainable,
    }
}

/// How many of the items asked for a stream lands.
type Landed = Box<dyn FnMut(&[wire::NeedBytes]) -> u32>;

/// A conductor plus the shell it is driven against.
struct Sim {
    conductor: Conductor,
    clock: Arc<AtomicU64>,
    /// Every `drain` asked, in order.
    seen: Vec<(String, wire::DrainRequest)>,
    /// The camera-roll walks asked.
    order: Vec<String>,
    streamed: Vec<(String, Vec<wire::NeedBytes>)>,
    scheduled: usize,
    nudged: usize,
    long_runs: Vec<bool>,
    done: Vec<(String, bool)>,
    timers: Vec<(String, Duration)>,
    changed: usize,
    checks: Vec<wire::CheckBackupRequest>,
    /// What the core answers to a drain.
    answer: Box<dyn FnMut(&wire::DrainRequest) -> Drained>,
    /// How many items a stream lands.
    land: Landed,
    progressed_bytes: u64,
    /// Drains held until the test releases them.
    hold: bool,
    held_drains: Vec<(String, bool)>,
}

impl Sim {
    fn new(vaults: Vec<Held>) -> Self {
        let clock = Arc::new(AtomicU64::new(0));
        let ticks = clock.clone();
        let conductor = Conductor::with_clock(DEBOUNCE, move || ticks.load(Ordering::SeqCst));
        conductor.set_held(vaults);
        conductor.set_rules(Rules::default());
        Self {
            conductor,
            clock,
            seen: Vec::new(),
            order: Vec::new(),
            streamed: Vec::new(),
            scheduled: 0,
            nudged: 0,
            long_runs: Vec::new(),
            done: Vec::new(),
            timers: Vec::new(),
            changed: 0,
            checks: Vec::new(),
            answer: Box::new(|_| empty()),
            land: Box::new(|needs| u32::try_from(needs.len()).unwrap()),
            progressed_bytes: 0,
            hold: false,
            held_drains: Vec::new(),
        }
    }

    fn set_clock(&self, ms: u64) {
        self.clock.store(ms, Ordering::SeqCst);
    }

    /// Perform actions the way the service does, answering from the script,
    /// until nothing is left to answer.
    fn run(&mut self, actions: Vec<Action>) {
        let mut work: std::collections::VecDeque<Action> = actions.into();
        while let Some(action) = work.pop_front() {
            let more = match action {
                Action::Drain { vault, request } => {
                    self.seen.push((vault.clone(), request));
                    self.order
                        .push(if request.asked { "pass asked" } else { "pass" }.to_owned());
                    if self.hold {
                        self.held_drains.push((vault, false));
                        Vec::new()
                    } else {
                        let answer = (self.answer)(&request);
                        self.conductor.drained(&vault, &answer)
                    }
                }
                Action::FlushRecords { vault, request } => {
                    self.seen.push((vault.clone(), request));
                    if self.hold {
                        self.held_drains.push((vault, true));
                        Vec::new()
                    } else {
                        let answer = (self.answer)(&request);
                        self.conductor.records_flushed(&vault, &answer)
                    }
                }
                Action::Stream { vault, needs } => {
                    let landed = (self.land)(&needs);
                    self.streamed.push((vault, needs));
                    self.conductor.streamed(landed, self.progressed_bytes)
                }
                Action::Schedule => {
                    self.scheduled += 1;
                    Vec::new()
                }
                Action::Nudge => {
                    self.nudged += 1;
                    Vec::new()
                }
                Action::LongRun(start) => {
                    self.long_runs.push(start);
                    Vec::new()
                }
                Action::WindowDone { window, drained } => {
                    self.done.push((window, drained));
                    Vec::new()
                }
                Action::Timer { name, after } => {
                    self.timers.push((name, after));
                    Vec::new()
                }
                Action::Check { request } => {
                    self.checks.push(request);
                    Vec::new()
                }
                Action::Changed => {
                    self.changed += 1;
                    Vec::new()
                }
                Action::CancelTimer { .. } => Vec::new(),
            };
            work.extend(more);
        }
    }

    /// Release the oldest held drain with `answer`.
    fn release(&mut self, answer: &Drained) {
        let (vault, records) = self.held_drains.remove(0);
        let more = if records {
            self.conductor.records_flushed(&vault, answer)
        } else {
            self.conductor.drained(&vault, answer)
        };
        self.run(more);
    }

    fn release_records(&mut self, answer: &Drained) {
        let at = self
            .held_drains
            .iter()
            .position(|(_, records)| *records)
            .expect("a records flush");
        let (vault, _) = self.held_drains.remove(at);
        let more = self.conductor.records_flushed(&vault, answer);
        self.run(more);
    }

    fn requests(&self) -> Vec<&wire::DrainRequest> {
        self.seen.iter().map(|(_, request)| request).collect()
    }

    fn deadlines(&self) -> Vec<u64> {
        self.requests().iter().map(|r| r.deadline_ms).collect()
    }
}

fn link(online: bool, metered: Option<bool>, charging: Option<bool>) -> wire::LinkChanged {
    wire::LinkChanged {
        online,
        metered: metered.unwrap_or(false),
        charging: charging.unwrap_or(false),
        metered_known: metered.is_some(),
        charging_known: charging.is_some(),
    }
}

#[test]
fn one_vault_is_driven_the_first_that_can_be_drained() {
    // ONE VAULT PER PHONE IN V0 (#1209, R1): the conductor drives the first held vault that can
    // be drained, with the whole budget.
    let mut sim = Sim::new(vec![held("a", true), held("b", true)]);
    let actions = sim.conductor.trigger(Reason::Scheduled, 60_000);
    sim.run(actions);
    let vaults: Vec<_> = sim.seen.iter().map(|(vault, _)| vault.as_str()).collect();
    assert_eq!(vaults, ["a"]);
    assert_eq!(sim.deadlines(), [60_000], "the budget is not divided");
    assert_eq!(sim.conductor.facts().last.len(), 1);
}

#[test]
fn the_foregrounds_no_deadline_is_passed_through() {
    // `0` means "run until nothing the rule admits is left".
    let mut sim = Sim::new(vec![held("a", true), held("b", true)]);
    let actions = sim.conductor.trigger(Reason::BecameActive, 0);
    sim.run(actions);
    assert_eq!(sim.deadlines(), [0]);
}

#[test]
fn a_resting_holding_is_skipped_for_the_one_that_can_use_the_budget() {
    let mut sim = Sim::new(vec![held("a", true), held("resting", false)]);
    let actions = sim.conductor.trigger(Reason::Scheduled, 60_000);
    sim.run(actions);
    assert_eq!(sim.deadlines(), [60_000]);
    assert_eq!(sim.seen[0].0, "a");
}

#[test]
fn a_frozen_holding_is_skipped_because_the_gateway_would_refuse_it_anyway() {
    let mut sim = Sim::new(vec![held("gone", false), held("a", true)]);
    let actions = sim.conductor.trigger(Reason::Scheduled, 60_000);
    sim.run(actions);
    assert_eq!(sim.seen.len(), 1);
    assert_eq!(sim.seen[0].0, "a");
}

#[test]
fn a_device_holding_nothing_drainable_runs_nothing_and_a_window_that_had_nothing_to_do_drained() {
    let mut sim = Sim::new(vec![held("resting", false)]);
    let actions = sim.conductor.window_granted("centraid-sync-pass", 60_000);
    sim.run(actions);
    assert!(sim.seen.is_empty());
    // A WINDOW THAT HAD NOTHING TO DO DRAINED: there was nothing to send.
    assert_eq!(sim.done, [("centraid-sync-pass".to_owned(), true)]);
    assert!(all_drained(&[]));
    let mut none = Sim::new(Vec::new());
    let actions = none.conductor.trigger(Reason::Scheduled, 60_000);
    none.run(actions);
    assert!(none.seen.is_empty());
}

#[test]
fn a_granted_window_is_told_whether_every_gateway_was_fed() {
    let mut sim = Sim::new(vec![held("a", true)]);
    sim.answer = Box::new(|_| {
        Drained::Response(wire::DrainResponse {
            stopped: wire::DrainStop::Deadline as i32,
            pending_bytes: 9,
            ..Default::default()
        })
    });
    let actions = sim.conductor.window_granted("centraid-night-shift", 60_000);
    sim.run(actions);
    assert_eq!(sim.done, [("centraid-night-shift".to_owned(), false)]);
}

#[test]
fn edits_coalesce_and_a_stale_debounce_timer_cannot_drop_the_last_edit() {
    let mut sim = Sim::new(vec![held("a", true)]);
    let first = sim.conductor.commit_landed();
    sim.run(first);
    assert!(sim.seen.is_empty());
    sim.set_clock(1_499);
    let inside = sim.conductor.commit_landed();
    sim.run(inside);
    sim.set_clock(1_500);
    let early = sim.conductor.timer(COMMIT_TIMER);
    sim.run(early);
    assert!(sim.seen.is_empty());
    sim.set_clock(2_999);
    let due = sim.conductor.timer(COMMIT_TIMER);
    sim.run(due);
    assert_eq!(sim.seen.len(), 1);
    assert!(sim.requests()[0].wants_snapshot);
    let stale = sim.conductor.timer(MAX_STALENESS_TIMER);
    sim.run(stale);
    assert_eq!(sim.seen.len(), 1);
}

#[test]
fn continuous_edits_arm_one_max_age_timer_and_flush_even_while_typing_continues() {
    let mut sim = Sim::new(vec![held("a", true)]);
    for index in 0..10 {
        sim.set_clock(index * 1_000);
        let commit = sim.conductor.commit_landed();
        sim.run(commit);
    }
    assert!(sim.seen.is_empty());
    assert_eq!(
        sim.timers
            .iter()
            .filter(|(name, _)| name == MAX_STALENESS_TIMER)
            .count(),
        1
    );
    sim.set_clock(10_000);
    let maximum = sim.conductor.timer(MAX_STALENESS_TIMER);
    sim.run(maximum);
    assert_eq!(sim.seen.len(), 1);
    assert!(sim.requests()[0].wants_snapshot);
}

#[test]
fn becoming_active_is_not_debounced_because_opening_the_app_is_worth_a_pass() {
    let mut sim = Sim::new(vec![held("a", true)]);
    for _ in 0..2 {
        let actions = sim.conductor.trigger(Reason::BecameActive, 0);
        sim.run(actions);
    }
    assert_eq!(sim.seen.len(), 2);
}

#[test]
fn the_rule_and_the_link_cross_with_every_pass_and_an_unknown_reading_is_the_expensive_one() {
    // A guess wrong towards cheap spends a data plan; a guess wrong towards
    // expensive delays a photograph.
    let mut sim = Sim::new(vec![held("a", true)]);
    sim.conductor.set_rules(Rules {
        rule: TransferRule::WifiAndCellularPhotos,
        include_videos: false,
    });
    let actions = sim.conductor.trigger(Reason::Scheduled, 20_000);
    sim.run(actions);
    let sent = sim.requests()[0];
    assert_eq!(sent.rule, wire::TransferRule::WifiAndCellularPhotos as i32);
    assert!(sent.exclude_videos);
    assert!(sent.metered);
    assert!(!sent.charging);
    // AND A KNOWN LINK IS CARRIED AS IT IS.
    let known = sim
        .conductor
        .link_changed(&link(false, Some(false), Some(true)));
    sim.run(known);
    let actions = sim.conductor.trigger(Reason::Scheduled, 20_000);
    sim.run(actions);
    let sent = sim.requests()[1];
    assert!(!sent.metered);
    assert!(sent.charging);
    assert_eq!(sim.conductor.facts().link.metered, Some(false));
}

#[test]
fn commits_and_immediate_requests_flush_records() {
    let mut sim = Sim::new(vec![held("a", true)]);
    for (reason, deadline) in [
        (Reason::SessionOpened, 0),
        (Reason::BecameActive, 0),
        (Reason::Scheduled, 30_000),
        (Reason::BackUpNow, 0),
        (Reason::EnteredBackground, 25_000),
        (Reason::Restored, 0),
        (Reason::Paired, 0),
    ] {
        let actions = sim.conductor.trigger(reason, deadline);
        sim.run(actions);
    }
    let snapshots: Vec<_> = sim.requests().iter().map(|r| r.wants_snapshot).collect();
    assert_eq!(snapshots, [false, false, false, true, true, true, true]);
    let forcing: Vec<_> = Reason::ALL
        .into_iter()
        .filter(|r| r.wants_snapshot())
        .collect();
    assert_eq!(
        forcing,
        [
            Reason::AfterCommit,
            Reason::BackUpNow,
            Reason::EnteredBackground,
            Reason::Restored,
            Reason::Paired
        ]
    );
}

#[test]
fn only_the_button_is_the_member_asking_leaving_the_screen_times_a_snapshot_and_asks_nothing() {
    // #1080 A24.
    let mut sim = Sim::new(vec![held("a", true)]);
    for reason in [
        Reason::EnteredBackground,
        Reason::BackUpNow,
        Reason::Restored,
        Reason::Scheduled,
    ] {
        let actions = sim.conductor.trigger(reason, 0);
        sim.run(actions);
    }
    let pairs: Vec<_> = sim
        .requests()
        .iter()
        .map(|r| (r.wants_snapshot, r.asked))
        .collect();
    // LEAVING SENDS THE SNAPSHOT WITHOUT THE ASK: under MANUAL it must not seal
    // an original, nor a video off the charger.
    assert_eq!(
        pairs,
        [(true, false), (true, true), (true, false), (false, false)]
    );
    let asking: Vec<_> = Reason::ALL.into_iter().filter(|r| r.asked()).collect();
    assert_eq!(asking, [Reason::BackUpNow]);
}

#[test]
fn opening_becoming_active_and_back_up_now_start_the_engine() {
    let mut sim = Sim::new(vec![held("a", true)]);
    for reason in [
        Reason::SessionOpened,
        Reason::BecameActive,
        Reason::BackUpNow,
    ] {
        let actions = sim.conductor.trigger(reason, 0);
        sim.run(actions);
    }
    assert_eq!(sim.order, ["pass", "pass", "pass asked"]);
}

#[test]
fn a_link_that_went_down_runs_nothing_and_a_flapping_one_runs_once_per_debounce() {
    let mut sim = Sim::new(vec![held("a", true)]);
    let down = sim
        .conductor
        .link_changed(&link(false, Some(false), Some(false)));
    sim.run(down);
    assert!(sim.seen.is_empty());
    let up = sim
        .conductor
        .link_changed(&link(true, Some(false), Some(false)));
    sim.run(up);
    assert_eq!(sim.seen.len(), 1);
    let again = sim
        .conductor
        .link_changed(&link(true, Some(false), Some(false)));
    assert!(
        again
            .iter()
            .any(|a| matches!(a, Action::Timer { name, .. } if name == "link"))
    );
    sim.run(again);
    assert_eq!(sim.seen.len(), 1);
    sim.set_clock(DEBOUNCE.as_millis() as u64 + 1);
    let later = sim
        .conductor
        .link_changed(&link(true, Some(false), Some(false)));
    sim.run(later);
    assert_eq!(sim.seen.len(), 2);
}

#[test]
fn a_commit_a_moment_ago_does_not_swallow_the_move_to_wifi() {
    let mut sim = Sim::new(vec![held("a", true)]);
    let commit = sim.conductor.commit_landed();
    sim.run(commit);
    sim.set_clock(1_500);
    let flushed = sim.conductor.timer(COMMIT_TIMER);
    sim.run(flushed);
    let up = sim
        .conductor
        .link_changed(&link(true, Some(false), Some(false)));
    sim.run(up);
    assert_eq!(sim.seen.len(), 2);
}

#[test]
fn a_network_named_while_the_first_pass_runs_is_used_when_that_pass_ends() {
    let mut sim = Sim::new(vec![held("a", true)]);
    sim.hold = true;
    let opened = sim.conductor.trigger(Reason::SessionOpened, 0);
    sim.run(opened);
    let wifi = sim
        .conductor
        .link_changed(&link(true, Some(false), Some(false)));
    sim.run(wifi);
    assert_eq!(sim.seen.len(), 1);
    assert!(sim.seen[0].1.metered);
    sim.release(&empty());
    let asked: Vec<_> = sim
        .requests()
        .iter()
        .map(|request| (request.metered, request.reach_now))
        .collect();
    assert_eq!(asked, [(true, false), (false, true)]);
    sim.release(&empty());
    assert_eq!(sim.seen.len(), 2);
    assert!(!sim.conductor.facts().busy.contains("a"));
}

#[test]
fn bytes_the_core_asked_for_are_streamed_in_and_the_pass_runs_again_without_a_second_snapshot() {
    let mut sim = Sim::new(vec![held("a", true)]);
    let mut round = 0;
    sim.answer = Box::new(move |_| {
        round += 1;
        if round == 1 {
            with_needs(vec![need(1)], 0)
        } else {
            empty()
        }
    });
    let actions = sim.conductor.trigger(Reason::BackUpNow, 0);
    sim.run(actions);
    assert_eq!(sim.streamed, [("a".to_owned(), vec![need(1)])]);
    let snapshots: Vec<_> = sim.requests().iter().map(|r| r.wants_snapshot).collect();
    assert_eq!(snapshots, [true, false]);
    // THE MEMBER'S ASK COVERS THE WHOLE PASS, every round of it (A24).
    let asked: Vec<_> = sim.requests().iter().map(|r| r.asked).collect();
    assert_eq!(asked, [true, true]);
}

#[test]
fn the_same_ask_twice_is_no_progress_and_a_library_that_will_not_produce_bytes_cannot_spin() {
    let mut sim = Sim::new(vec![held("a", true)]);
    sim.answer = Box::new(|_| with_needs(vec![need(2)], 0));
    let actions = sim.conductor.trigger(Reason::BecameActive, 0);
    sim.run(actions);
    assert_eq!(sim.seen.len(), 2);
    let mut again = Sim::new(vec![held("a", true)]);
    again.answer = Box::new(|_| with_needs(vec![need(2)], 0));
    again.land = Box::new(|_| 0);
    let actions = again.conductor.trigger(Reason::BecameActive, 0);
    again.run(actions);
    assert_eq!(again.seen.len(), 2);
}

#[test]
fn local_candidates_are_ingested_even_when_no_gateway_can_be_reached() {
    let mut sim = Sim::new(vec![held("a", true)]);
    let candidate = wire::NeedBytes {
        os_ref: "image:external_primary:1".to_owned(),
        source_key: "origin:asset".to_owned(),
        version_token: "volume:7".to_owned(),
        paired_role: "original".to_owned(),
        ..Default::default()
    };
    let expected = candidate.clone();
    let mut round = 0;
    sim.answer = Box::new(move |_| {
        round += 1;
        Drained::Response(wire::DrainResponse {
            stopped: wire::DrainStop::Unreachable as i32,
            need_bytes: if round == 1 {
                vec![need(1), candidate.clone()]
            } else {
                Vec::new()
            },
            ..Default::default()
        })
    });
    let actions = sim.conductor.trigger(Reason::AfterCommit, 0);
    sim.run(actions);
    assert_eq!(sim.streamed, [("a".to_owned(), vec![expected])]);
    assert_eq!(sim.seen.len(), 2);
    assert!(
        matches!(&sim.conductor.facts().last["a"], Pass::Ran(answer) if answer.stopped == Stopped::Unreachable)
    );
}

#[test]
fn provider_failures_that_advance_the_core_wait_queue_reach_older_candidates() {
    let mut sim = Sim::new(vec![held("a", true)]);
    let mut round = 0;
    sim.answer = Box::new(move |_| {
        round += 1;
        if round <= 3 {
            with_needs(vec![need(round)], 0)
        } else {
            empty()
        }
    });
    sim.land = Box::new(|_| 0);
    let actions = sim.conductor.trigger(Reason::AfterCommit, 0);
    sim.run(actions);
    assert_eq!(sim.streamed.len(), 3);
    assert_eq!(sim.seen.len(), 4);
}

#[test]
fn a_large_original_continues_while_bundles_progress_and_stops_when_one_does_not() {
    let mut sim = Sim::new(vec![held("a", true)]);
    let mut round = 0;
    sim.answer = Box::new(move |_| {
        round += 1;
        // THE SAME ASK EACH ROUND; rounds two and three moved the window the
        // round before them sealed, round four did not.
        with_needs(vec![need(3)], u32::from((2..=3).contains(&round)))
    });
    let actions = sim.conductor.trigger(Reason::BackUpNow, 0);
    sim.run(actions);
    assert_eq!(sim.seen.len(), 4);
    let mut progressing = Sim::new(vec![held("a", true)]);
    let mut remaining = 20;
    progressing.answer = Box::new(move |_| {
        if remaining == 0 {
            empty()
        } else {
            remaining -= 1;
            with_needs(vec![need(3)], 1)
        }
    });
    let actions = progressing.conductor.trigger(Reason::BackUpNow, 0);
    progressing.run(actions);
    assert_eq!(progressing.seen.len(), 21);
}

#[test]
fn productive_batches_run_until_the_engine_finishes() {
    let mut sim = Sim::new(vec![held("a", true)]);
    let mut round = 0u8;
    sim.answer = Box::new(move |_| {
        round += 1;
        if round <= 20 {
            with_needs(vec![need(round)], 1)
        } else {
            empty()
        }
    });
    let actions = sim.conductor.trigger(Reason::BackUpNow, 0);
    sim.run(actions);
    assert_eq!(sim.seen.len(), 21);
    assert!(!sim.conductor.facts().backing_up);

    let mut active = Sim::new(vec![held("a", true)]);
    let mut active_round = 0u8;
    active.answer = Box::new(move |_| {
        active_round += 1;
        if active_round <= 20 {
            with_needs(vec![need(active_round)], 1)
        } else {
            empty()
        }
    });
    let actions = active.conductor.trigger(Reason::BecameActive, 0);
    active.run(actions);
    assert_eq!(active.seen.len(), 21);
}

#[test]
fn a_paused_native_reader_keeps_going_while_its_byte_offset_advances() {
    let mut sim = Sim::new(vec![held("a", true)]);
    let mut round = 0;
    sim.answer = Box::new(move |_| {
        round += 1;
        if round <= 20 {
            with_needs(vec![need(1)], 0)
        } else {
            empty()
        }
    });
    sim.land = Box::new(|_| 0);
    sim.progressed_bytes = 4 * 1024 * 1024;
    let actions = sim.conductor.trigger(Reason::BackUpNow, 0);
    sim.run(actions);
    assert_eq!(sim.streamed.len(), 20);
    assert_eq!(sim.seen.len(), 21);
    assert!(!sim.conductor.facts().backing_up);
}

#[test]
fn alternating_unproductive_asks_stop_when_the_cycle_repeats() {
    let mut sim = Sim::new(vec![held("a", true)]);
    let mut round = 0u32;
    sim.answer = Box::new(move |_| {
        round += 1;
        let which = if round % 2 == 1 { 1 } else { 2 };
        with_needs(vec![need(which)], 0)
    });
    let actions = sim.conductor.trigger(Reason::BackUpNow, 0);
    sim.run(actions);
    assert_eq!(sim.seen.len(), 3);
    assert!(!sim.conductor.facts().backing_up);
}

#[test]
fn a_round_stops_when_too_little_of_the_budget_is_left() {
    let mut sim = Sim::new(vec![held("a", true)]);
    sim.answer = Box::new(|_| with_needs(vec![need(4)], 0));
    // THE FIRST ROUND TOOK ALMOST ALL OF THE VAULT'S SHARE.
    let actions = sim.conductor.trigger(Reason::Scheduled, 10_000);
    sim.set_clock(9_000);
    sim.run(actions);
    assert_eq!(sim.seen.len(), 1);
    assert!(sim.streamed.is_empty());
}

#[test]
fn a_second_back_up_now_joins_the_first_and_both_answer_when_it_ends() {
    let mut sim = Sim::new(vec![held("a", true)]);
    sim.hold = true;
    let first = sim.conductor.trigger(Reason::BackUpNow, 0);
    sim.run(first);
    assert!(sim.conductor.facts().backing_up);
    let second = sim.conductor.trigger(Reason::BackUpNow, 0);
    assert!(second.is_empty(), "a press while it runs joins it");
    sim.release(&empty());
    assert_eq!(sim.seen.len(), 1);
    assert!(!sim.conductor.facts().backing_up);
    // THE LONG RUN IS HELD FOR THE WHOLE OF IT AND ALWAYS RELEASED.
    assert_eq!(sim.long_runs, [true, false]);
}

#[test]
fn leaving_the_app_flushes_records_while_the_media_pass_is_still_running() {
    let mut sim = Sim::new(vec![held("a", true)]);
    sim.hold = true;
    let foreground = sim.conductor.trigger(Reason::BecameActive, 0);
    sim.run(foreground);
    let leaving = sim.conductor.entered_background();
    sim.run(leaving);
    assert_eq!(sim.seen.len(), 2);
    assert!(sim.seen[1].1.wants_snapshot);
    assert!(sim.seen[1].1.records_only);
    assert!(!sim.seen[0].1.wants_snapshot);
    sim.release_records(&empty());
    assert_eq!(sim.done, [(BACKGROUND_WINDOW.to_owned(), true)]);
    assert!(sim.conductor.facts().busy.contains("a"));
    sim.release(&empty());
    assert!(!sim.conductor.facts().busy.contains("a"));
}

#[test]
fn a_pass_that_is_not_owed_a_snapshot_is_refused_while_one_runs() {
    let mut sim = Sim::new(vec![held("a", true)]);
    sim.hold = true;
    let first = sim.conductor.trigger(Reason::Scheduled, 60_000);
    sim.run(first);
    let second = sim.conductor.trigger(Reason::Connectivity, 0);
    sim.run(second);
    // THE DOOR IS CALLED ONCE, and the second run reports Busy.
    assert_eq!(sim.seen.len(), 1);
    assert!(sim.conductor.facts().busy.contains("a"));
    sim.release(&empty());
    assert!(!sim.conductor.facts().busy.contains("a"));
}

#[test]
fn a_failed_immediate_records_flush_ends_its_window_without_cancelling_the_video() {
    let mut sim = Sim::new(vec![held("a", true)]);
    sim.hold = true;
    let first = sim.conductor.trigger(Reason::BecameActive, 0);
    sim.run(first);
    let leaving = sim.conductor.entered_background();
    sim.run(leaving);
    sim.release_records(&Drained::Response(wire::DrainResponse {
        stopped: wire::DrainStop::Refused as i32,
        ..Default::default()
    }));
    assert_eq!(sim.done, [(BACKGROUND_WINDOW.to_owned(), false)]);
    assert_eq!(sim.held_drains.len(), 1);
    assert!(sim.conductor.facts().busy.contains("a"));
}

#[test]
fn the_next_window_is_asked_for_on_every_path_including_one_that_stopped_short() {
    // A `BGTaskRequest` IS ONE-SHOT. A pass that only resubmitted when it
    // emptied the spool would run once in the life of an install, which reads
    // to a member as "it worked the first day".
    let mut sim = Sim::new(vec![held("a", true)]);
    sim.answer = Box::new(|_| {
        Drained::Response(wire::DrainResponse {
            stopped: wire::DrainStop::Unreachable as i32,
            pending_bytes: 900,
            ..Default::default()
        })
    });
    let actions = sim.conductor.trigger(Reason::Scheduled, 20_000);
    sim.run(actions);
    assert_eq!(sim.scheduled, 1);
    let mut none = Sim::new(vec![held("a", true)]);
    none.answer = Box::new(|_| Drained::Unavailable);
    let actions = none.conductor.trigger(Reason::Scheduled, 20_000);
    none.run(actions);
    assert_eq!(none.scheduled, 1);
}

#[test]
fn leaving_the_app_arms_the_windows_again() {
    let mut sim = Sim::new(vec![held("a", true)]);
    let actions = sim.conductor.entered_background();
    assert!(actions.contains(&Action::Schedule));
    sim.run(actions);
}

fn stopped(stop: wire::DrainStop) -> wire::DrainResponse {
    wire::DrainResponse {
        stopped: stop as i32,
        ..Default::default()
    }
}

fn records_behind() -> wire::ClassStatus {
    wire::ClassStatus {
        class: wire::BackupClass::Records as i32,
        owed: 1,
        ..Default::default()
    }
}

fn photos_wait(reason: wire::WaitReason) -> wire::ClassStatus {
    wire::ClassStatus {
        class: wire::BackupClass::Originals as i32,
        owed: 3,
        waiting: vec![wire::Waiting {
            reason: reason as i32,
            count: 3,
        }],
        ..Default::default()
    }
}

/// How many one-off windows leaving the app asked for, when the pass came to `answer`.
fn asked_on_leaving(answer: &Drained, on: &wire::LinkChanged) -> usize {
    let mut sim = Sim::new(vec![held("a", true)]);
    let told = sim.conductor.link_changed(on);
    sim.run(told);
    let answer = answer.clone();
    sim.answer = Box::new(move |_| answer.clone());
    let leaving = sim.conductor.entered_background();
    sim.run(leaving);
    assert_eq!(sim.done.len(), 1);
    let late = sim.conductor.timer(LEAVING_TIMER);
    sim.run(late);
    sim.nudged
}

#[test]
fn leaving_with_something_left_that_may_go_asks_for_one_more_window() {
    use wire::DrainStop as Stop;
    use wire::WaitReason as Wait;
    let wifi = link(true, Some(false), Some(false));
    let with = |stop, classes: Vec<wire::ClassStatus>| {
        Drained::Response(wire::DrainResponse {
            classes,
            ..stopped(stop)
        })
    };
    let silent = |classes: Vec<wire::ClassStatus>| {
        Drained::Response(wire::DrainResponse {
            classes,
            retry_after_ms: 30_000,
            ..stopped(Stop::Unreachable)
        })
    };
    for (what, answer, windows) in [
        ("nothing is left", empty(), 0),
        (
            "the time ran out",
            Drained::Response(stopped(Stop::Deadline)),
            1,
        ),
        ("a photo was not read in", with_needs(vec![need(1)], 0), 1),
        (
            "an edit came after the records went",
            with(Stop::Empty, vec![records_behind()]),
            1,
        ),
        (
            "photos the other pass has not reached",
            with(Stop::Empty, vec![photos_wait(Wait::Window)]),
            1,
        ),
        (
            "photos held for the member's tap",
            with(Stop::Empty, vec![photos_wait(Wait::Ask)]),
            0,
        ),
        (
            "photos only in iCloud",
            with(Stop::Empty, vec![photos_wait(Wait::Icloud)]),
            0,
        ),
        (
            "the gateway did not answer and has edits to get",
            silent(vec![records_behind()]),
            1,
        ),
        ("the gateway did not answer and has all", silent(vec![]), 0),
        (
            "no gateway is paired, and a photo was read in",
            with(Stop::Unreachable, vec![records_behind()]),
            0,
        ),
        ("no gateway is paired", Drained::Unpaired, 0),
        ("the core could not be asked", Drained::Unavailable, 1),
        (
            "the gateway has no room",
            with(Stop::Refused, vec![records_behind()]),
            0,
        ),
        (
            "another gateway answered",
            with(Stop::Untrusted, vec![records_behind()]),
            0,
        ),
        ("the vault moved", Drained::Moved { at_ms: 1 }, 0),
    ] {
        assert_eq!(asked_on_leaving(&answer, &wifi), windows, "{what}");
    }
}

#[test]
fn what_the_rule_keeps_off_this_network_asks_for_no_window_and_no_network_is_not_one() {
    let edits = Drained::Response(wire::DrainResponse {
        classes: vec![records_behind()],
        retry_after_ms: 30_000,
        ..stopped(wire::DrainStop::Unreachable)
    });
    let cellular = link(true, Some(true), Some(false));
    assert_eq!(asked_on_leaving(&edits, &cellular), 0);
    assert_eq!(asked_on_leaving(&edits, &link(false, None, None)), 1);
}

#[test]
fn a_pass_that_leaving_could_not_start_asks_for_what_the_running_one_has_still_to_send() {
    for (classes, windows) in [
        (vec![photos_wait(wire::WaitReason::Bytes)], 1),
        (Vec::new(), 0),
    ] {
        let mut sim = Sim::new(vec![held("a", true)]);
        sim.hold = true;
        let first = sim.conductor.trigger(Reason::BecameActive, 0);
        sim.run(first);
        let leaving = sim.conductor.entered_background();
        sim.run(leaving);
        sim.release_records(&Drained::Response(wire::DrainResponse {
            classes,
            ..stopped(wire::DrainStop::Empty)
        }));
        assert_eq!(sim.nudged, windows);
        sim.release(&Drained::Response(stopped(wire::DrainStop::Deadline)));
        assert_eq!(sim.nudged, windows, "the other pass asks for nothing");
    }
}

#[test]
fn a_leaving_pass_cut_short_asks_while_it_can_and_never_twice_for_one_leaving() {
    let mut sim = Sim::new(vec![held("a", true)]);
    sim.hold = true;
    for leaving in 1..=2 {
        let left = sim.conductor.entered_background();
        sim.run(left);
        assert_eq!(
            sim.timers.last(),
            Some(&(
                LEAVING_TIMER.to_owned(),
                Duration::from_millis(BACKGROUND_GRACE_MS)
            ))
        );
        for _ in 0..2 {
            let out_of_time = sim.conductor.timer(LEAVING_TIMER);
            sim.run(out_of_time);
        }
        assert_eq!(sim.nudged, leaving);
        sim.release(&Drained::Response(stopped(wire::DrainStop::Deadline)));
        assert_eq!(sim.nudged, leaving);
    }
}

#[test]
fn a_pass_answers_what_the_core_answered_and_nothing_it_worked_out_itself() {
    let mut sim = Sim::new(vec![held("a", true)]);
    sim.answer = Box::new(|_| {
        Drained::Response(wire::DrainResponse {
            stopped: wire::DrainStop::Empty as i32,
            acked_at_ms: Some(1_700_000_000_000),
            confirmed_parts: 41,
            ..Default::default()
        })
    });
    let actions = sim.conductor.trigger(Reason::Scheduled, 25_000);
    sim.run(actions);
    let Some(Pass::Ran(answer)) = sim.conductor.facts().last.get("a").cloned() else {
        panic!("the vault's pass ran");
    };
    assert_eq!(answer.acked_at_ms, Some(1_700_000_000_000));
    assert_eq!(answer.confirmed_parts, 41);
    assert_eq!(answer.stopped, Stopped::Empty);
    assert!(answer.drained());
}

#[test]
fn no_core_to_ask_is_not_a_failure_and_is_not_a_sentence() {
    let mut sim = Sim::new(vec![held("a", true)]);
    sim.answer = Box::new(|_| Drained::Unavailable);
    let actions = sim.conductor.trigger(Reason::Scheduled, 25_000);
    sim.run(actions);
    assert_eq!(
        sim.conductor.facts().last.get("a"),
        Some(&Pass::Unavailable)
    );
}

#[test]
fn every_stop_reason_is_read_as_the_core_said_it() {
    for (stop, expected) in [
        (wire::DrainStop::Empty, Stopped::Empty),
        (wire::DrainStop::Deadline, Stopped::Deadline),
        (wire::DrainStop::Unreachable, Stopped::Unreachable),
        (wire::DrainStop::Untrusted, Stopped::Untrusted),
        (wire::DrainStop::Refused, Stopped::Refused),
        // "UPDATE YOUR GATEWAY" IS A REFUSAL THE MEMBER ACTS ON, not a wait.
        (wire::DrainStop::TooOld, Stopped::Refused),
        // UNSPECIFIED IS READ AS UNREACHABLE, DELIBERATELY: the safe reading of
        // "I do not know why it stopped" leaves the claim behind.
        (wire::DrainStop::Unspecified, Stopped::Unreachable),
    ] {
        let mut sim = Sim::new(vec![held("a", true)]);
        sim.answer = Box::new(move |_| {
            Drained::Response(wire::DrainResponse {
                stopped: stop as i32,
                ..Default::default()
            })
        });
        let actions = sim.conductor.trigger(Reason::Scheduled, 25_000);
        sim.run(actions);
        let Some(Pass::Ran(answer)) = sim.conductor.facts().last.get("a").cloned() else {
            panic!("ran");
        };
        assert_eq!(answer.stopped, expected, "{stop:?}");
    }
}

#[test]
fn a_moved_vault_is_an_answer_dated_by_the_gateway_and_reported_for_the_shelf_to_freeze() {
    let moved = Drained::of(Err(wire::Error {
        code: wire::ErrorCode::VaultMoved as i32,
        moved: Some(wire::VaultMoved {
            current_epoch: 2,
            moved_at_ms: 1_780_000_000_000,
        }),
        ..Default::default()
    }));
    let mut sim = Sim::new(vec![held("a", true)]);
    sim.answer = Box::new(move |_| moved.clone());
    let actions = sim.conductor.trigger(Reason::Scheduled, 10_000);
    sim.run(actions);
    let facts = sim.conductor.facts();
    assert_eq!(facts.moved.iter().cloned().collect::<Vec<_>>(), ["a"]);
    let Some(Pass::Ran(answer)) = facts.last.get("a").cloned() else {
        panic!("ran");
    };
    assert_eq!(answer.stopped, Stopped::Moved);
    assert_eq!(answer.moved_at_ms, Some(1_780_000_000_000));
    assert!(!all_drained(&[Outcome {
        vault_id: "a".to_owned(),
        pass: Pass::Ran(answer),
        reason: Reason::Scheduled,
    }]));
    // A REFUSAL THAT IS NOT A MOVE IS "NO PASS RAN", including "a drain is
    // already running".
    let busy = Drained::of(Err(wire::Error {
        code: wire::ErrorCode::InvalidRequest as i32,
        ..Default::default()
    }));
    assert_eq!(busy, Drained::Unavailable);
}

#[test]
fn a_run_reports_its_outcome() {
    let mut sim = Sim::new(vec![held("a", true), held("b", true)]);
    let actions = sim.conductor.trigger(Reason::Scheduled, 60_000);
    sim.run(actions);
    let facts = sim.conductor.facts();
    let reasons: BTreeMap<_, _> = facts.last.keys().map(|k| (k.clone(), ())).collect();
    assert_eq!(reasons.len(), 1, "one vault in v0");
}

#[test]
fn registration_is_worded_for_what_the_os_took() {
    use crate::strings::Locale;
    let en = Locale::En;
    let both = Registration {
        short: true,
        long: true,
    };
    assert_eq!(
        both.sentence(en, "ios"),
        "Centraid catches up in the background."
    );
    assert!(both.registered());
    assert!(
        Registration {
            short: false,
            long: true
        }
        .sentence(en, "ios")
        .starts_with("Centraid backs up in the background.")
    );
    assert!(
        Registration {
            short: true,
            long: false
        }
        .sentence(en, "ios")
        .starts_with("Centraid catches up in the background.")
    );
    let none = Registration {
        short: false,
        long: false,
    };
    assert!(!none.registered());
    assert_eq!(
        none.sentence(en, "ios"),
        "Background App Refresh is off, so Centraid only catches up when you open it."
    );
    assert_eq!(
        none.sentence(en, "android"),
        "This phone doesn’t let Centraid catch up in the background."
    );
}

#[test]
fn changing_the_rule_starts_a_pass_and_asks_for_the_windows_again() {
    let mut sim = Sim::new(vec![held("a", true)]);
    let actions = sim.conductor.rule_changed();
    assert!(actions.contains(&Action::Schedule));
    assert!(actions.contains(&Action::Changed));
    sim.run(actions);
    assert_eq!(sim.seen.len(), 1);
}

#[test]
fn the_default_link_is_unknown_and_so_the_expensive_answer() {
    assert_eq!(Link::UNKNOWN.metered, None);
    assert_eq!(Link::UNKNOWN.charging, None);
}

// ---- what crosses the door, both ways (CoreBackupDoorsSpec's pass cases) ----------

#[test]
fn the_pass_carries_the_rule_the_link_the_snapshot_the_videos_negation_and_the_ask() {
    use super::conditions::Conditions;
    let conditions = Conditions {
        rules: Rules {
            rule: TransferRule::WifiAndCellularPhotos,
            include_videos: false,
        },
        link: Link {
            online: true,
            metered: Some(true),
            charging: Some(false),
        },
    };
    let sent = conditions.request(25_000, Reason::BackUpNow);
    assert_eq!(sent.deadline_ms, 25_000);
    assert_eq!(sent.rule, wire::TransferRule::WifiAndCellularPhotos as i32);
    assert!(sent.metered && !sent.charging && sent.wants_snapshot);
    // THE MEMBER'S TAP CROSSES AS ITS OWN BIT (#1080 A24).
    assert!(sent.asked);
    // THE WIRE CARRIES THE NEGATION: included is the zero value.
    assert!(sent.exclude_videos);
    let whole = Conditions {
        rules: Rules::default(),
        link: Link::UNKNOWN,
    }
    .request(0, Reason::EnteredBackground);
    assert!(whole.wants_snapshot, "leaving the screen times a snapshot");
    // A SNAPSHOT NOBODY ASKED FOR carries no ask.
    assert!(!whole.asked && !whole.exclude_videos);
    assert_eq!(whole.rule, wire::TransferRule::WifiOnly as i32);
}

#[test]
fn the_answer_keeps_the_gateways_clock_and_drops_a_hash_of_the_wrong_length() {
    let mut sim = Sim::new(vec![held("a", true)]);
    sim.answer = Box::new(|_| {
        Drained::Response(wire::DrainResponse {
            pending_bytes: 900,
            stopped: wire::DrainStop::Deadline as i32,
            acked_at_ms: Some(1_790_000_000_000),
            confirmed_parts: 12,
            waiting_bytes_parts: 3,
            need_bytes: vec![
                need(1),
                // A HASH OF THE WRONG LENGTH IS DROPPED, never streamed against.
                wire::NeedBytes {
                    content_hash: vec![0; 3],
                    os_ref: "L/2".to_owned(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        })
    });
    let actions = sim.conductor.trigger(Reason::Scheduled, 20_000);
    sim.run(actions);
    let Some(Pass::Ran(answer)) = sim.conductor.facts().last.get("a").cloned() else {
        panic!("ran");
    };
    assert_eq!(answer.stopped, Stopped::Deadline);
    assert_eq!(answer.pending_bytes, 900);
    assert_eq!(answer.acked_at_ms, Some(1_790_000_000_000));
    assert_eq!(answer.confirmed_parts, 12);
    assert_eq!(answer.waiting_bytes_parts, 3);
    assert_eq!(answer.need_bytes, vec![need(1)]);
    assert!(!answer.drained());
}

#[test]
fn every_reason_a_pass_is_named_for_has_a_trigger() {
    // A TRIGGER WITH NO CALLER IS A PASS THAT NEVER RUNS: `afterRestore` was
    // written, documented and tabled, and nothing called it, so a restored phone
    // counted its whole library as not backed up. Each reason has an entry point
    // that starts a pass carrying exactly what the reason says.
    type Start = Box<dyn Fn(&Conductor) -> Vec<Action>>;
    let entries: Vec<(Reason, Start)> = vec![
        (
            Reason::SessionOpened,
            Box::new(|c| c.trigger(Reason::SessionOpened, 0)),
        ),
        (
            Reason::BecameActive,
            Box::new(|c| c.trigger(Reason::BecameActive, 0)),
        ),
        (Reason::AfterCommit, Box::new(|c| c.commit_landed())),
        (
            Reason::Connectivity,
            Box::new(|c| c.link_changed(&link(true, Some(false), Some(false)))),
        ),
        (Reason::Retry, Box::new(|c| c.timer(REACH_TIMER))),
        (
            Reason::Scheduled,
            Box::new(|c| c.window_granted("centraid-sync-pass", 1_000)),
        ),
        (
            Reason::BackUpNow,
            Box::new(|c| c.trigger(Reason::BackUpNow, 0)),
        ),
        (
            Reason::EnteredBackground,
            Box::new(|c| c.entered_background()),
        ),
        (
            Reason::Restored,
            Box::new(|c| c.trigger(Reason::Restored, 0)),
        ),
        (Reason::Paired, Box::new(|c| c.trigger(Reason::Paired, 0))),
        (Reason::RuleChanged, Box::new(|c| c.rule_changed())),
    ];
    assert_eq!(entries.len(), Reason::ALL.len());
    for (reason, start) in entries {
        let mut sim = Sim::new(vec![held("a", true)]);
        let actions = start(&sim.conductor);
        sim.run(actions);
        if reason == Reason::AfterCommit {
            sim.set_clock(1_500);
            let due = sim.conductor.timer(COMMIT_TIMER);
            sim.run(due);
        }
        assert_eq!(sim.seen.len(), 1, "{reason:?} starts one pass");
        let sent = sim.requests()[0];
        assert_eq!(sent.wants_snapshot, reason.wants_snapshot(), "{reason:?}");
        assert_eq!(sent.asked, reason.asked(), "{reason:?}");
    }
}

#[test]
fn one_requested_restore_keeps_draining_eligible_batches() {
    let mut sim = Sim::new(vec![held("a", true)]);
    let mut round = 0;
    sim.answer = Box::new(move |_| {
        round += 1;
        Drained::Response(wire::DrainResponse {
            stopped: wire::DrainStop::Empty as i32,
            restore_more: round < 3,
            ..Default::default()
        })
    });
    let actions = sim.conductor.trigger(Reason::BackUpNow, 0);
    sim.run(actions);
    assert!(sim.streamed.is_empty());
    assert_eq!(
        sim.requests()
            .iter()
            .map(|r| (r.asked, r.wants_snapshot))
            .collect::<Vec<_>>(),
        [(true, true), (true, false), (true, false)]
    );
}

#[test]
fn photos_that_stopped_coming_back_are_tried_again_when_the_timer_runs_out() {
    use super::conductor::{RESTORE_RETRY_MS, RESTORE_TIMER};
    let mut sim = Sim::new(vec![held("a", true)]);
    let mut round = 0;
    sim.answer = Box::new(move |_| {
        round += 1;
        Drained::Response(wire::DrainResponse {
            stopped: wire::DrainStop::Unreachable as i32,
            restore_waiting: round < 3,
            ..Default::default()
        })
    });
    let retries = |sim: &Sim| {
        sim.timers
            .iter()
            .filter(|(name, after)| {
                name == RESTORE_TIMER && after.as_millis() == u128::from(RESTORE_RETRY_MS)
            })
            .count()
    };
    let first = sim.conductor.trigger(Reason::SessionOpened, 0);
    sim.run(first);
    assert_eq!((sim.seen.len(), retries(&sim)), (1, 1));
    let second = sim.conductor.timer(RESTORE_TIMER);
    sim.run(second);
    assert_eq!(
        (sim.seen.len(), retries(&sim)),
        (2, 2),
        "tried again, still waiting"
    );
    let third = sim.conductor.timer(RESTORE_TIMER);
    sim.run(third);
    assert_eq!(
        (sim.seen.len(), retries(&sim)),
        (3, 2),
        "nothing waiting: no more timers"
    );
}

#[test]
fn a_backup_device_that_did_not_answer_is_tried_again_on_its_turn_or_when_the_network_changes() {
    let mut sim = Sim::new(vec![held("a", true)]);
    sim.answer = Box::new(|_| {
        Drained::Response(wire::DrainResponse {
            stopped: wire::DrainStop::Unreachable as i32,
            retry_after_ms: 30_000,
            ..Default::default()
        })
    });
    let home_wifi = link(true, Some(false), Some(false));
    let changed = sim.conductor.link_changed(&home_wifi);
    sim.run(changed);
    assert!(
        sim.timers
            .contains(&(REACH_TIMER.to_owned(), Duration::from_secs(30)))
    );
    sim.set_clock(5_000);
    let charger = sim
        .conductor
        .link_changed(&link(true, Some(false), Some(true)));
    sim.run(charger);
    sim.set_clock(35_000);
    let turn = sim.conductor.timer(REACH_TIMER);
    sim.run(turn);
    let cellular = sim
        .conductor
        .link_changed(&link(true, Some(true), Some(true)));
    sim.set_clock(40_000);
    sim.run(cellular);
    let tapped = sim.conductor.trigger(Reason::BackUpNow, 0);
    sim.run(tapped);
    let at_once: Vec<bool> = sim.seen.iter().map(|(_, asked)| asked.reach_now).collect();
    assert_eq!(at_once, [true, false, false, true, true]);
}

#[test]
fn a_check_stops_the_pass_and_the_photos_and_they_go_on_when_it_is_over() {
    let mut sim = Sim::new(vec![held("v", true)]);
    sim.hold = true;
    let mut asked = 0;
    sim.answer = Box::new(move |_| {
        asked += 1;
        if asked == 1 {
            with_needs(vec![need(1)], 0)
        } else {
            empty()
        }
    });
    let pass = sim.conductor.trigger(Reason::BecameActive, 0);
    sim.run(pass);
    let check = sim.conductor.start_check();
    sim.run(check);
    assert_eq!(sim.checks.len(), 1);
    assert!(sim.conductor.check_going());
    assert!(
        sim.conductor.start_check().is_empty(),
        "one check at a time"
    );

    sim.release(&Drained::Unavailable);
    assert_eq!(sim.seen.len(), 1, "the pass that stopped waits");
    assert!(sim.conductor.facts().running, "and its run is still there");
    let reconnected = sim.conductor.trigger(Reason::Connectivity, 0);
    sim.run(reconnected);
    assert_eq!(sim.seen.len(), 1, "nothing new starts");

    sim.hold = false;
    let over = sim.conductor.check_ended();
    sim.run(over);
    assert!(
        sim.seen.len() > 1 && sim.streamed.len() == 1,
        "{:?}",
        sim.seen
    );
    let facts = sim.conductor.facts();
    assert!(!facts.running && !sim.conductor.check_going());
}

#[test]
fn a_photo_in_hand_when_a_check_starts_is_the_last_until_it_is_over() {
    let mut sim = Sim::new(vec![held("v", true)]);
    let pass = sim.conductor.trigger(Reason::BackUpNow, 0);
    assert!(pass.contains(&Action::LongRun(true)));
    let stream = sim
        .conductor
        .drained("v", &with_needs(vec![need(1), need(2)], 0));
    assert!(matches!(stream.last(), Some(Action::Stream { .. })));
    let check = sim.conductor.start_check();
    sim.run(check);
    let landed = sim.conductor.streamed(1, 7);
    sim.run(landed);
    assert!(sim.seen.is_empty() && sim.streamed.is_empty());
    assert!(
        sim.conductor.back_up_now_going(),
        "the member's own pass is kept"
    );

    let over = sim.conductor.check_ended();
    sim.run(over);
    assert_eq!(sim.seen.len(), 1);
    assert!(sim.seen[0].1.asked, "it goes on as the member's own");
    assert_eq!(sim.long_runs, [false]);
}

#[test]
fn edits_and_leaving_the_app_during_a_check_still_send_records() {
    let mut sim = Sim::new(vec![held("v", true)]);
    let check = sim.conductor.start_check();
    sim.run(check);
    let commit = sim.conductor.trigger(Reason::AfterCommit, 0);
    sim.run(commit);
    let left = sim.conductor.entered_background();
    sim.run(left);
    assert!(sim.seen.len() == 2 && sim.seen.iter().all(|(_, r)| r.records_only));
    assert_eq!(sim.done, [(BACKGROUND_WINDOW.to_owned(), true)]);

    let over = sim.conductor.check_ended();
    sim.run(over);
    assert_eq!(sim.seen.len(), 3, "one full pass follows for the rest");
    assert!(!sim.seen[2].1.records_only);
}
