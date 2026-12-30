//! The Backup screen and its line, ported from the Kotlin specs that pinned them
//! (`BackupScreenSpec`, `BackupStatusSpec`, the `BackupClaim` half of
//! `CustodyAndBackupClaimSpec`, the status parts of `CoreBackupDoorsSpec`).
//!
//! The screen is driven through its `Screen` interface over a scripted door: a
//! reading a test sets, the clock the core stamped on it, and a counter of how
//! many times it was read. What goes through the real core is
//! `crates/screens/tests/backup.rs`.

use std::cell::{Cell, RefCell};

use centraid_api_proto::core_v1 as wire;
use centraid_core::screens::ScreenCtx;
use centraid_core::{CoreError, Result};
use prost::Message;
use wire::backup_line::Tone;
use wire::screen_event::Kind as E;

use super::check::Check;
use super::line::{self, STALE_MS};
use super::reading::Reading;
use super::{claim, doors, freeze, home, routes};
use crate::custody::secrets::{self, VaultSecrets};
use crate::screen::{Ctx, Environment, Screen, TimerOp};
use crate::strings::{Locale, backup as words, fill};
use crate::testing::FakeShell;

const NOW: i64 = 1_790_000_000_000;
const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
const EN: Locale = Locale::En;
const SEED: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

// ---- readings ------------------------------------------------------------

fn gateway(id: &str, label: &str, addr: Option<&str>, seen: i64, ack: i64) -> wire::Destination {
    wire::Destination {
        gateway_id: id.to_owned(),
        label: label.to_owned(),
        addrs: addr.map(str::to_owned).into_iter().collect(),
        last_seen_ms: seen,
        last_ack_ms: ack,
        ..Default::default()
    }
}

fn home_laptop() -> wire::Destination {
    gateway(
        "gw-1",
        "Home laptop",
        Some("192.168.1.20:7443"),
        NOW - 2 * MINUTE,
        NOW,
    )
}

fn nas() -> wire::Destination {
    gateway("gw-2", "", None, 0, 0)
}

/// The screen spec's reading: ten items, acknowledged two minutes ago.
fn status(destinations: Vec<wire::Destination>) -> wire::BackupStatusResponse {
    wire::BackupStatusResponse {
        destinations,
        acked_at_ms: Some(NOW - 2 * MINUTE),
        last_snapshot_ms: Some(NOW - MINUTE),
        content_total: 10,
        content_confirmed: 10,
        ..Default::default()
    }
}

/// A device row's second line as both shells draw it: what it holds, then how it stands.
fn said(data: &wire::BackupHomeData) -> &str {
    data.status
        .as_ref()
        .map_or("", |line| line.sentence.as_str())
}

fn row_line(row: &wire::BackupDestinationRow) -> String {
    [row.held.as_str(), &row.standing]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" \u{b7} ")
}

fn reading(status: &wire::BackupStatusResponse) -> Reading {
    Reading::from_wire(status)
}

fn waiting(rows: &[(wire::WaitReason, u64)]) -> Vec<wire::Waiting> {
    rows.iter()
        .map(|(reason, count)| wire::Waiting {
            reason: *reason as i32,
            count: *count,
        })
        .collect()
}

// ---- the scripted door ----------------------------------------------------

struct Fake {
    status: RefCell<Option<wire::BackupStatusResponse>>,
    reads: Cell<u32>,
    clock_ms: Cell<Option<i64>>,
}

impl ScreenCtx for Fake {
    fn now_ms(&self) -> Option<i64> {
        self.clock_ms.get()
    }

    fn load(&self, request: &wire::LoadRequest) -> Result<wire::LoadResponse> {
        assert_eq!(
            (request.app.as_str(), request.query.as_str()),
            ("shell", "backup-status")
        );
        self.reads.set(self.reads.get() + 1);
        match self.status.borrow().clone() {
            Some(status) => Ok(wire::LoadResponse {
                answer: Some(wire::AppQueryResponse {
                    answer: Some(wire::app_query_response::Answer::ShellBackupStatus(
                        Box::new(wire::ShellBackupStatus {
                            status: Some(status),
                            now_ms: NOW,
                        }),
                    )),
                }),
                tables: vec!["backup".to_owned(), "blob".to_owned()],
            }),
            None => Err(CoreError::Unavailable {
                reason: "no core".to_owned(),
            }),
        }
    }

    fn act(&self, _: &wire::ActRequest) -> Result<wire::ActResponse> {
        Err(CoreError::Unavailable {
            reason: "the backup screen writes nothing to the vault".to_owned(),
        })
    }

    fn push(&self, _: wire::ScreenUpdate) {}

    fn wake_after(&self, _: std::time::Duration) {}

    /// The device's ledger of paired gateways, which is what the reading names.
    fn vault(&self, request: centraid_core::screens::VaultRequest) -> Result<wire::Response> {
        use centraid_core::screens::VaultRequest;
        match request {
            VaultRequest::Pins(_) => Ok(wire::Response {
                kind: Some(wire::response::Kind::Pins(wire::PinsResponse {
                    destinations: self
                        .status
                        .borrow()
                        .as_ref()
                        .map(|status| status.destinations.clone())
                        .unwrap_or_default(),
                })),
            }),
            other => Err(CoreError::Unavailable {
                reason: format!("the scripted door answers no {other:?}"),
            }),
        }
    }
}

/// A Backup screen over a scripted core and a shell with two stores.
struct Page {
    fake: Fake,
    env: Environment,
    screen: Box<dyn Screen>,
    secrets: VaultSecrets,
    shell: FakeShell,
    /// Effects asked and not yet answered.
    effects: Vec<wire::Effect>,
    /// The tags of the off-thread jobs asked and not yet answered, oldest first.
    jobs: Vec<String>,
    /// Whether the platform took a background window.
    background: bool,
    timers: Vec<(String, bool)>,
    /// What the page said to other screens.
    posts: Vec<(String, wire::ScreenEvent)>,
    others_redrawn: usize,
    /// What the phone said about alerts, shared by every turn as the runtime shares it.
    alerts: crate::kit::permission::AlertBoard,
}

impl Page {
    fn over(status: wire::BackupStatusResponse) -> Self {
        let secrets = VaultSecrets::new();
        let mut shell = FakeShell::default();
        shell
            .synced
            .insert(secrets::SEED_KEY.to_owned(), SEED.to_owned());
        shell.device.insert(
            secrets::LOCAL_WORDS.to_owned(),
            vec!["abandon"; 24].join(" "),
        );
        Self {
            fake: Fake {
                status: RefCell::new(Some(status)),
                reads: Cell::new(0),
                clock_ms: Cell::new(None),
            },
            env: Environment {
                platform: "ios".to_owned(),
                ..Environment::default()
            },
            screen: home::build(&routes::home(), &secrets).expect("the screen builds"),
            secrets,
            shell,
            effects: Vec::new(),
            jobs: Vec::new(),
            background: true,
            timers: Vec::new(),
            posts: Vec::new(),
            others_redrawn: 0,
            alerts: crate::kit::permission::AlertBoard::default(),
        }
    }

    /// Opened and every answer the shell gives delivered.
    fn open(status: wire::BackupStatusResponse) -> Self {
        let mut page = Self::over(status);
        page.send(E::Appeared(wire::Appeared {}));
        page.serve();
        page
    }

    /// The backup device answered the run's first ask.
    fn answered(&mut self) {
        if let Some(status) = self.fake.status.borrow_mut().as_mut() {
            status.gateway_tries += 1;
        }
        self.send(E::DataChanged(wire::DataChanged::default()));
    }

    fn send(&mut self, event: E) {
        let ctx = Ctx::new(&self.fake, &self.env).with_alerts(self.alerts.clone());
        let effects = self
            .screen
            .update(wire::ScreenEvent { kind: Some(event) }, &ctx);
        let done = ctx.finish();
        for op in done.timers {
            match op {
                TimerOp::Start(name, _) => self.timers.push((name, true)),
                TimerOp::Cancel(name) => self.timers.push((name, false)),
            }
        }
        self.jobs.extend(done.jobs.into_iter().map(|(tag, _)| tag));
        self.posts.extend(done.posts);
        self.others_redrawn += usize::from(done.redraw_all);
        self.effects.extend(effects);
    }

    /// Home's line over the same ledger.
    fn line(&self) -> wire::BackupLine {
        let status = self.fake.status.borrow().clone().expect("a status");
        line::line(
            EN,
            Some(&reading(&status)),
            status.frozen,
            self.secrets.conductor().back_up_now_going(),
            NOW,
        )
    }

    fn card(&self) -> wire::BackupCard {
        self.data().card.expect("a card")
    }

    fn say(&mut self, kind: wire::backup_home_event::Kind) {
        self.send(E::BackupHome(wire::BackupHomeEvent { kind: Some(kind) }));
    }

    /// Answer the effects a shell answers itself; leave the calls.
    fn serve(&mut self) {
        while let Some(at) = self.effects.iter().position(|effect| {
            matches!(
                effect.kind,
                Some(
                    wire::effect::Kind::Secrets(_)
                        | wire::effect::Kind::SyncedProbe(_)
                        | wire::effect::Kind::BackgroundProbe(_)
                )
            )
        }) {
            let effect = self.effects.remove(at);
            let outcome = match effect.kind {
                Some(wire::effect::Kind::Secrets(batch)) => {
                    wire::effect_result::Outcome::Secrets(self.shell.batch(&batch))
                }
                Some(wire::effect::Kind::SyncedProbe(_)) => {
                    wire::effect_result::Outcome::SyncedStatus(wire::SyncedSecretsStatus {
                        accepts: self.shell.synced_accepts,
                    })
                }
                _ => wire::effect_result::Outcome::BackgroundStatus(wire::BackgroundStatus {
                    registered: self.background,
                }),
            };
            self.send(E::EffectResult(wire::EffectResult {
                effect_id: 0,
                outcome: Some(outcome),
            }));
        }
    }

    /// Answer the oldest job with `response`: what the core answered, or nothing
    /// when it refused.
    fn answer_job(&mut self, response: Option<wire::response::Kind>) {
        let tag = self.jobs.remove(0);
        let called = wire::VaultCalled {
            response: response
                .map(|kind| wire::Response { kind: Some(kind) }.encode_to_vec())
                .unwrap_or_default(),
            error: None,
        };
        self.send(E::OffThreadDone(wire::OffThreadDone {
            tag,
            bytes: called.encode_to_vec(),
        }));
    }

    /// What the pass service does with the screen's ask: it takes it off the conductor's inbox.
    fn service_takes_the_ask(&self) -> Vec<wire::pass_asked::Ask> {
        self.secrets.conductor().take_asks()
    }

    fn state(&self) -> wire::BackupHomeState {
        let ctx = Ctx::new(&self.fake, &self.env).with_alerts(self.alerts.clone());
        match self.screen.view(&ctx).kind {
            Some(wire::view_state::Kind::BackupHome(state)) => state,
            other => panic!("not the backup screen: {other:?}"),
        }
    }

    fn data(&self) -> wire::BackupHomeData {
        match self.state().body {
            Some(wire::backup_home_state::Body::Data(data)) => *data,
            other => panic!("the screen is not ready: {other:?}"),
        }
    }

    fn reads(&self) -> u32 {
        self.fake.reads.get()
    }

    fn set_status(&self, status: wire::BackupStatusResponse) {
        *self.fake.status.borrow_mut() = Some(status);
    }
}

// ============================================================================
// The line (BackupStatusSpec)
// ============================================================================

fn lined(status: &wire::BackupStatusResponse, frozen: bool) -> wire::BackupLine {
    line::line(EN, Some(&reading(status)), frozen, false, NOW)
}

fn steady() -> wire::BackupStatusResponse {
    wire::BackupStatusResponse {
        destinations: vec![gateway(
            "gw-1",
            "Home laptop",
            Some("192.168.1.20:7443"),
            NOW - MINUTE,
            NOW - 2 * MINUTE,
        )],
        acked_at_ms: Some(NOW - 2 * MINUTE),
        last_snapshot_ms: Some(NOW - 2 * MINUTE),
        content_total: 1_240,
        content_confirmed: 1_240,
        ..Default::default()
    }
}

#[test]
fn nothing_acknowledged_is_never_backed_up_whatever_else_the_reading_says() {
    let line = lined(
        &wire::BackupStatusResponse {
            acked_at_ms: None,
            ..steady()
        },
        false,
    );
    assert_eq!(line.sentence, words::backup_line_never(EN));
    assert!(!line.sentence.starts_with("Backed up"));
    assert_eq!(line.tone, Tone::Attention as i32);
}

#[test]
fn records_acknowledged_with_items_waiting_say_records_and_say_how_many() {
    let line = lined(
        &wire::BackupStatusResponse {
            content_confirmed: 1_203,
            photos_total: 1_240,
            photos_held: 1_203,
            waiting: waiting(&[(wire::WaitReason::Wifi, 30), (wire::WaitReason::Icloud, 7)]),
            ..steady()
        },
        false,
    );
    assert_eq!(line.sentence, "Backed up 2 minutes ago.");
    assert_eq!(
        line.status,
        "1,203 of 1,240 photos backed up. Waiting for Wi-Fi. 7 waiting in iCloud"
    );
    assert_eq!(line.detail, "");
    assert_eq!(
        line.waiting
            .iter()
            .map(|row| row.reason)
            .collect::<Vec<_>>(),
        vec![
            wire::backup_waiting_row::Reason::Wifi as i32,
            wire::backup_waiting_row::Reason::Icloud as i32
        ]
    );
    assert_eq!(
        line.waiting
            .iter()
            .map(|row| row.sentence.as_str())
            .collect::<Vec<_>>(),
        vec!["Waiting for Wi-Fi.", "7 waiting in iCloud."]
    );
    assert_eq!(
        line.accessibility_label,
        "Backed up 2 minutes ago. Waiting for Wi-Fi. 7 waiting in iCloud"
    );
}

#[test]
fn the_waits_a_member_acts_on_have_rows_of_their_own() {
    // The member's tap, and a machine that is not the gateway.
    let line = lined(
        &wire::BackupStatusResponse {
            content_confirmed: 1_203,
            waiting: waiting(&[(wire::WaitReason::Untrusted, 2), (wire::WaitReason::Ask, 4)]),
            ..steady()
        },
        false,
    );
    assert_eq!(
        line.waiting
            .iter()
            .map(|row| row.sentence.as_str())
            .collect::<Vec<_>>(),
        vec![
            "Waiting. Tap Back up now.",
            "Waiting. The device that answered isn’t your backup device."
        ]
    );
    // THE ROW'S NUMBERS ARE THE CORE'S, so a shell reading either sees one value.
    assert_eq!(
        wire::backup_waiting_row::Reason::Ask as i32,
        wire::WaitReason::Ask as i32
    );
    assert_eq!(
        wire::backup_waiting_row::Reason::Untrusted as i32,
        wire::WaitReason::Untrusted as i32
    );
    // AN IMPOSTOR AT THE GATEWAY'S ADDRESS earns a look, however recent the ack;
    // waiting for the member's tap does not.
    assert_eq!(line.tone, Tone::Attention as i32);
    let ask = lined(
        &wire::BackupStatusResponse {
            content_confirmed: 1_203,
            waiting: waiting(&[(wire::WaitReason::Ask, 4)]),
            ..steady()
        },
        false,
    );
    assert_eq!(ask.tone, Tone::Quiet as i32);
}

#[test]
fn a_gateway_that_refused_for_room_and_one_that_forgot_this_phone_have_rows_of_their_own() {
    let line = lined(
        &wire::BackupStatusResponse {
            content_confirmed: 1_200,
            waiting: waiting(&[
                (wire::WaitReason::Refused, 25),
                (wire::WaitReason::PairAgain, 15),
            ]),
            ..steady()
        },
        false,
    );
    assert_eq!(
        line.waiting
            .iter()
            .map(|row| row.sentence.as_str())
            .collect::<Vec<_>>(),
        vec![
            "Waiting. Your backup device is full.",
            "Waiting. Pair your backup device again."
        ]
    );
    assert_eq!(
        wire::backup_waiting_row::Reason::Refused as i32,
        wire::WaitReason::Refused as i32
    );
    assert_eq!(
        wire::backup_waiting_row::Reason::PairAgain as i32,
        wire::WaitReason::PairAgain as i32
    );
}

#[test]
fn a_rolled_back_device_that_refuses_writes_is_never_said_to_be_full() {
    let mut rolled_back = steady();
    rolled_back.destinations[0].rolled_back = true;
    rolled_back.content_confirmed = 1_200;
    rolled_back.waiting = waiting(&[(wire::WaitReason::Refused, 79)]);
    let line = lined(&rolled_back, false);
    assert!(line.waiting.is_empty(), "{:?}", line.waiting);
    assert_eq!(line.status, "Home laptop has an older backup");
}

/// A PAIRED GATEWAY WHOSE TOKEN THIS PHONE LACKS (an upgrade) must be able to pair again: the page's one
/// action is the pairing route, and "Back up now", which would do nothing, is not offered.
#[test]
fn a_paired_gateway_with_no_stored_token_offers_the_pairing_action() {
    let mut refused = steady();
    refused.destinations[0].pair_again = true;
    let mut page = Page::over(refused);
    page.send(E::Appeared(wire::Appeared {}));
    page.serve();
    let data = page.data();
    let card = data.card.expect("a card");
    assert_eq!(card.action(), wire::BackupCardAction::PairAgain);
    assert_eq!(data.add_destination, Some(routes::add_destination(false)));
}

/// THE CARD'S "Back up now" is for a backup that needs the member: a healthy card carries none.
#[test]
fn the_status_card_carries_back_up_now_only_when_the_backup_needs_the_member() {
    let healthy = Page::open(steady()).card();
    assert_eq!(healthy.title, "Backed up");
    assert_eq!(healthy.action(), wire::BackupCardAction::None);
    assert_eq!(healthy.action_label, "");

    let mut behind = steady();
    behind.destinations[0].behind_files = 12;
    behind.destinations[0].reach = wire::WaitReason::Gateway as i32;
    let card = Page::open(behind).card();
    assert_eq!(card.action(), wire::BackupCardAction::BackUpNow);
    assert_eq!(card.action_label, words::backup_now(EN));
}

/// RULING 28: THE STATUS CARD THAT SAYS "PAIR IT AGAIN" CARRIES THE BUTTON, routed to the pairing page
/// the row uses; a phone every device knows carries none, and the row keeps its own words.
#[test]
fn the_status_card_offers_pair_again_when_a_device_does_not_know_the_phone() {
    let healthy = steady();
    let mut page = Page::over(healthy);
    page.send(E::Appeared(wire::Appeared {}));
    page.serve();
    assert_eq!(page.card().action(), wire::BackupCardAction::None);

    let mut refused = steady();
    refused.destinations[0].pair_again = true;
    let mut page = Page::over(refused);
    page.send(E::Appeared(wire::Appeared {}));
    page.serve();
    let data = page.data();
    let card = data.card.clone().expect("a card");
    assert_eq!(card.title, "Pair again");
    assert_eq!(card.action_label, words::backup_card_pair_again(EN));
    assert_eq!(data.add_destination, Some(routes::add_destination(false)));
}

#[test]
fn every_gateway_refusing_this_phones_token_reads_pair_again_never_all_backed_up() {
    // THE LEDGER STILL SAYS EVERYTHING IS ACKNOWLEDGED: nothing waits, so no row
    // can say otherwise; the mark on the gateway does.
    let mut refused = steady();
    refused.destinations[0].pair_again = true;
    let line = lined(&refused, false);
    assert_eq!(line.sentence, "Home laptop doesn’t recognize this phone");
    assert_eq!(line.status, words::backup_status_pair_again(EN));
    assert!(!line.sentence.starts_with("Backed up"));
    assert!(!line.status.starts_with("Backed up"));
    assert_eq!(line.tone, Tone::Attention as i32);
    // A DEVICE THAT DOES NOT KNOW THIS PHONE CONFIRMS NOTHING: no "All ... is backed up" beside it,
    // only when it last did.
    assert!(line.detail.starts_with("Last backup "), "{}", line.detail);
    assert!(!line.accessibility_label.contains("backed up"));
    assert_eq!(
        line::behind_reason(EN, "UTC", &reading(&refused), NOW),
        Some(words::backup_line_pair_again(EN))
    );

    // A MOVED VAULT STILL SAYS SO ABOVE EVERYTHING.
    assert_eq!(
        lined(&refused, true).sentence,
        words::backup_line_frozen(EN)
    );
}

#[test]
fn everything_acknowledged_is_backed_up_quietly_at_the_gateways_time() {
    let line = lined(&steady(), false);
    assert_eq!(line.sentence, "Backed up 2 minutes ago.");
    assert_eq!(line.detail, "");
    assert_eq!(line.tone, Tone::Quiet as i32);
}

#[test]
fn no_gateway_paired_is_an_offer_to_pair_not_a_status() {
    let line = lined(
        &wire::BackupStatusResponse {
            destinations: Vec::new(),
            ..steady()
        },
        false,
    );
    assert_eq!(line.sentence, words::backup_line_unpaired(EN));
    assert_eq!(line.tone, Tone::Attention as i32);
}

#[test]
fn a_moved_vault_says_so_above_everything_else() {
    let line = lined(&steady(), true);
    assert_eq!(line.sentence, "Moved to another phone");
    assert_eq!(line.detail, "Read-only here.");
    assert_eq!(
        line.accessibility_label,
        "Moved to another phone. Read-only here"
    );
    assert_eq!(line.tone, Tone::Attention as i32);
}

#[test]
fn an_old_acknowledgement_or_a_gateway_unreached_for_days_earns_attention() {
    let old = wire::BackupStatusResponse {
        acked_at_ms: Some(NOW - 4 * DAY),
        ..steady()
    };
    assert_eq!(lined(&old, false).tone, Tone::Attention as i32);
    let mut unreached = steady();
    unreached.destinations[0].last_seen_ms = NOW - 5 * DAY;
    assert_eq!(lined(&unreached, false).tone, Tone::Attention as i32);
    unreached.destinations[0].last_seen_ms = 0;
    assert_eq!(lined(&unreached, false).tone, Tone::Attention as i32);
    assert_eq!(STALE_MS, 3 * DAY);
}

/// **B11.** A clock set a year ahead and corrected leaves an acknowledgement dated in the
/// future; it must not read as a recent, healthy backup.
#[test]
fn an_acknowledgement_dated_in_the_future_earns_attention() {
    let ahead = wire::BackupStatusResponse {
        acked_at_ms: Some(NOW + 300 * DAY),
        ..steady()
    };
    assert_eq!(lined(&ahead, false).tone, Tone::Attention as i32);
    // Two clocks a few minutes apart are not a clock that was set ahead.
    let close = wire::BackupStatusResponse {
        acked_at_ms: Some(NOW + MINUTE),
        ..steady()
    };
    assert_ne!(lined(&close, false).tone, Tone::Attention as i32);
}

#[test]
fn a_vault_the_core_could_not_be_asked_about_draws_no_line_at_all() {
    assert_eq!(
        line::line(EN, None, false, false, NOW),
        wire::BackupLine::default()
    );
}

#[test]
fn how_long_ago_is_elapsed_time_and_a_clock_ahead_of_ours_is_just_now() {
    let ago = |then: i64| line::ago(EN, then, NOW);
    assert_eq!(ago(NOW), "just now");
    assert_eq!(ago(NOW + 5 * MINUTE), "just now");
    assert_eq!(ago(NOW - MINUTE), "1 minute ago");
    assert_eq!(ago(NOW - 59 * MINUTE), "59 minutes ago");
    assert_eq!(ago(NOW - 60 * MINUTE), "1 hour ago");
    assert_eq!(ago(NOW - 5 * HOUR), "5 hours ago");
    assert_eq!(ago(NOW - DAY), "1 day ago");
    assert_eq!(ago(NOW - 3 * DAY), "3 days ago");
}

#[test]
fn counts_group_their_digits() {
    assert_eq!(line::grouped(0), "0");
    assert_eq!(line::grouped(999), "999");
    assert_eq!(line::grouped(1_000), "1,000");
    assert_eq!(line::grouped(1_234_567), "1,234,567");
}

#[test]
fn a_moved_vault_freezes_with_what_is_only_here_since_the_last_acknowledgement() {
    let held = reading(&steady());
    assert_eq!(freeze::for_reading(Some(&held), None), None);
    let partial = reading(&wire::BackupStatusResponse {
        content_confirmed: 1_200,
        ..steady()
    });
    let moved = freeze::for_reading(Some(&partial), Some(NOW)).expect("moved");
    assert_eq!(moved.unacked, 40);
    assert_eq!(moved.since_ms, NOW - 2 * MINUTE);
    // THE LEDGER ALONE IS ENOUGH: a vault the core remembers as moved freezes on
    // the next read, with no pass needed.
    let remembered = reading(&wire::BackupStatusResponse {
        frozen: true,
        ..steady()
    });
    assert_eq!(
        freeze::for_reading(Some(&remembered), None)
            .expect("moved")
            .unacked,
        0
    );
    // NOTHING EVER ACKNOWLEDGED: the move's own time dates it.
    let never = reading(&wire::BackupStatusResponse {
        acked_at_ms: None,
        ..steady()
    });
    assert_eq!(
        freeze::for_reading(Some(&never), Some(NOW))
            .expect("moved")
            .since_ms,
        NOW
    );
}

#[test]
fn the_status_reads_the_ledger_destinations_counts_and_why_the_rest_waits() {
    let wired = wire::BackupStatusResponse {
        destinations: vec![wire::Destination {
            pair_again: true,
            ..nas()
        }],
        acked_at_ms: Some(NOW - MINUTE),
        last_snapshot_ms: Some(NOW - 30_000),
        content_total: 12,
        content_confirmed: 9,
        pending_bytes: 4_096,
        spool_bytes: 2_048,
        waiting: waiting(&[
            (wire::WaitReason::Wifi, 2),
            (wire::WaitReason::Wifi, 1),
            (wire::WaitReason::Unspecified, 5),
            (wire::WaitReason::Charger, 0),
        ]),
        frozen: true,
        ..Default::default()
    };
    let read = reading(&wired);
    assert_eq!(read.unconfirmed(), 3);
    assert_eq!(read.last_ack_ms, Some(NOW - MINUTE));
    assert_eq!(read.last_snapshot_ms, Some(NOW - 30_000));
    // ZERO IS "NEVER" ON THE WIRE, and never a time.
    assert_eq!(read.destinations[0].last_seen_ms, None);
    assert_eq!(read.destinations[0].last_ack_ms, None);
    assert_eq!(
        reading(&status(vec![home_laptop()])).destinations[0].last_ack_ms,
        Some(NOW)
    );
    assert!(read.destinations[0].pair_again);
    // Reasons add up per reason; an unspecified one, and one with no items, are absent.
    assert_eq!(read.waiting_for(wire::WaitReason::Wifi), 3);
    assert_eq!(read.waiting.len(), 1);
    assert_eq!((read.pending_bytes, read.spool_bytes), (4_096, 2_048));
    assert!(read.frozen);
    // Nothing confirmed beyond the total is a count below zero, never a wrap.
    let over = Reading {
        content_confirmed: 20,
        ..read
    };
    assert_eq!(over.unconfirmed(), 0);
}

// ============================================================================
// How a size is said
// ============================================================================

#[test]
fn bytes_are_decimal_and_rounded_down() {
    assert_eq!(claim::bytes(999), "999 bytes");
    assert_eq!(claim::bytes(12_345), "12 KB");
    assert_eq!(claim::bytes(12_345_678), "12.3 MB");
    // A TENTH BELOW 100 OF THE UNIT, WHOLE FROM THERE, rounded down: both sides of the line.
    assert_eq!(claim::bytes(99_999_999), "99.9 MB");
    assert_eq!(claim::bytes(100_000_000), "100 MB");
    assert_eq!(claim::bytes(340_000_000), "340 MB");
    // GIGABYTES UNDER A HUNDRED KEEP ONE DECIMAL, never rounded up (#1144).
    assert_eq!(claim::bytes(2_999_999_999), "2.9 GB");
    assert_eq!(claim::bytes(5_000_000_000), "5.0 GB");
    assert_eq!(claim::bytes(120_400_000_000), "120 GB");
}

// ============================================================================
// The screen (BackupScreenSpec)
// ============================================================================

fn paired() -> wire::BackupStatusResponse {
    status(vec![home_laptop()])
}

#[test]
fn a_read_draws_the_line_the_gateways_and_the_controls_every_word_finished() {
    let mut page = Page::over(paired());
    page.send(E::Appeared(wire::Appeared {}));
    // UNTIL THE PHONE'S OWN SETTINGS HAVE BEEN READ the screen is loading, never
    // the default rule flipping to the member's.
    assert!(matches!(
        page.state().page.and_then(|page| page.state),
        Some(wire::page_state::State::Loading(_))
    ));
    assert!(page.state().body.is_none());
    page.serve();
    page.shell.device.insert(
        super::rule::RULE_KEY.to_owned(),
        "wifi-and-cellular-photos".to_owned(),
    );
    let mut page = Page::over(paired());
    page.shell.device.insert(
        super::rule::RULE_KEY.to_owned(),
        "wifi-and-cellular-photos".to_owned(),
    );
    page.send(E::Appeared(wire::Appeared {}));
    page.serve();
    let data = page.data();
    assert_eq!(data.title, words::backup_title(EN));
    assert_eq!(page.line().sentence, "Backed up 2 minutes ago.");
    assert_eq!(
        data.destinations
            .iter()
            .map(|row| row.gateway_id.as_str())
            .collect::<Vec<_>>(),
        vec!["gw-1"]
    );
    assert_eq!(
        data.destinations
            .iter()
            .map(|row| row.label.as_str())
            .collect::<Vec<_>>(),
        vec!["Home laptop"]
    );
    assert_eq!(
        data.destinations
            .iter()
            .map(|row| row.detail.as_str())
            .collect::<Vec<_>>(),
        vec!["192.168.1.20:7443 · Reached 2 minutes ago"]
    );
    assert_eq!(
        data.destinations[0].accessibility_label,
        "Home laptop. 192.168.1.20:7443 · Reached 2 minutes ago"
    );
    assert_eq!(data.devices_heading, words::backup_devices_heading(EN));
    assert_eq!(
        data.forget_label, "",
        "Forget lives on the device's own page"
    );
    assert_eq!(
        data.destinations[0].open,
        Some(routes::device("gw-1", false)),
        "the row is a key that opens the device page"
    );
    assert_eq!(
        data.rule_choices
            .iter()
            .map(|choice| choice.stored.as_str())
            .collect::<Vec<_>>(),
        vec!["wifi-only", "wifi-and-cellular-photos", "manual"]
    );
    assert_eq!(
        data.rule_choices
            .iter()
            .map(|choice| choice.picked)
            .collect::<Vec<_>>(),
        vec![false, true, false]
    );
    assert_eq!(
        data.rule_choices[0].sentence,
        "Full-size photos and videos back up and download on Wi-Fi only."
    );
    assert!(data.include_videos);
    assert_eq!(data.include_videos_label, "Include videos");
    assert_eq!((said(&data), data.background_notice.as_str()), ("", ""));
}

#[test]
fn a_gateway_that_refused_this_phones_token_says_to_pair_it_again_where_it_says_when_it_was_reached()
 {
    let mut refused = home_laptop();
    refused.pair_again = true;
    let page = Page::open(status(vec![refused.clone()]));
    let data = page.data();
    assert_eq!(
        data.destinations[0].detail,
        "192.168.1.20:7443 · Reached 2 minutes ago"
    );
    assert_eq!(
        page.line().sentence,
        "Home laptop doesn’t recognize this phone"
    );
    let all_line = Page::open(status(vec![refused])).line();
    assert_eq!(
        all_line.sentence,
        "Home laptop doesn’t recognize this phone"
    );
}

#[test]
fn battery_saving_is_mentioned_only_once_a_backlog_has_stood_a_day() {
    let behind = |ack: i64, confirmed: u64, pending: u64| wire::BackupStatusResponse {
        acked_at_ms: Some(ack),
        content_confirmed: confirmed,
        pending_bytes: pending,
        ..status(vec![home_laptop()])
    };
    // BEHIND AND UNACKNOWLEDGED FOR MORE THAN A DAY: worth a sentence, and the
    // shell decides whether the platform is actually holding it back.
    let stood = Page::open(behind(NOW - 25 * HOUR, 7, 0)).data();
    assert_eq!(stood.battery_sentence, words::backup_battery(EN));
    assert_eq!(stood.battery_label, words::backup_battery_action(EN));
    // Sealed bytes still waiting are a backlog too.
    assert_eq!(
        Page::open(behind(NOW - 25 * HOUR, 10, 4_096))
            .data()
            .battery_sentence,
        words::backup_battery(EN)
    );
    let none = |status: wire::BackupStatusResponse| {
        let data = Page::open(status).data();
        assert_eq!(
            (data.battery_sentence.as_str(), data.battery_label.as_str()),
            ("", "")
        );
    };
    // A FRESH ACKNOWLEDGEMENT, an old one with nothing behind it, a vault never
    // acknowledged, nothing paired, a frozen vault: none.
    none(behind(NOW - 23 * HOUR, 7, 0));
    none(behind(NOW - 25 * HOUR, 10, 0));
    none(wire::BackupStatusResponse {
        acked_at_ms: None,
        content_confirmed: 0,
        ..paired()
    });
    none(wire::BackupStatusResponse {
        destinations: Vec::new(),
        ..behind(NOW - 25 * HOUR, 7, 0)
    });
    none(wire::BackupStatusResponse {
        frozen: true,
        ..behind(NOW - 25 * HOUR, 7, 0)
    });
}

#[test]
fn a_phone_that_will_not_wake_centraid_says_so_in_the_platforms_terms() {
    let mut page = Page::over(paired());
    page.background = false;
    page.send(E::Appeared(wire::Appeared {}));
    page.serve();
    assert_eq!(
        page.data().background_notice,
        "Background App Refresh is off, so Centraid only catches up when you open it."
    );
    let mut android = Page::over(paired());
    android.env.platform = "android".to_owned();
    android.background = false;
    android.send(E::Appeared(wire::Appeared {}));
    android.serve();
    assert_eq!(
        android.data().background_notice,
        "This phone doesn’t let Centraid back up in the background."
    );
    assert_eq!(Page::open(paired()).data().background_notice, "");
}

#[test]
fn a_vault_that_moved_offers_no_forget_no_add_and_a_forget_sent_anyway_asks_nothing() {
    // THE CORE REFUSES A FORGET: forgetting would drop the moved mark with the
    // gateway's row, and a later pairing would take the vault over with this
    // phone's older copy. And ON THE SIMULATOR the frozen old phone paired its
    // gateway from the add button, took the vault over with its stale copy, and
    // set the head over the newer phone's: a superseded phone comes back by
    // restoring. A button that can only fail is not drawn.
    let mut page = Page::open(wire::BackupStatusResponse {
        frozen: true,
        ..paired()
    });
    let data = page.data();
    assert_eq!(data.add_destination, None);
    page.say(wire::backup_home_event::Kind::ForgetDestination(
        wire::backup_home_event::ForgetDestination {
            gateway_id: "gw-1".to_owned(),
        },
    ));
    assert!(page.jobs.is_empty());
    assert_eq!(page.data().device, None);
    let live = Page::open(paired()).data();
    assert_eq!(live.add_destination, Some(routes::add_destination(false)));
}

#[test]
fn a_device_page_holds_forget_behind_a_confirm_and_closes_when_the_device_is_gone() {
    let mut page = Page::open(paired());
    page.screen =
        home::build(&routes::device("gw-1", false), &page.secrets).expect("the screen builds");
    page.send(E::Appeared(wire::Appeared {}));
    page.serve();
    let data = page.data();
    let device = data.device.expect("the device page is drawn");
    let row = device.row.expect("its row");
    assert_eq!(row.gateway_id, "gw-1");
    assert!(
        row.backed_up.starts_with("Last backup "),
        "the page says when the device last took a backup: {}",
        row.backed_up
    );
    assert_eq!(device.forget_label, words::backup_forget(EN));
    let confirm = device.forget_confirm.expect("a confirm");
    assert!(confirm.destructive);
    assert!(confirm.title.starts_with("Forget "));
    assert!(!data.close);

    let mut gone = Page::open(paired());
    gone.screen =
        home::build(&routes::device("gw-9", false), &gone.secrets).expect("the screen builds");
    gone.send(E::Appeared(wire::Appeared {}));
    gone.serve();
    let data = gone.data();
    assert!(data.device.is_none());
    assert!(data.close, "a page for a device that is not paired pops");

    let frozen_status = wire::BackupStatusResponse {
        frozen: true,
        ..paired()
    };
    let mut moved = Page::open(frozen_status);
    moved.screen =
        home::build(&routes::device("gw-1", false), &moved.secrets).expect("the screen builds");
    moved.send(E::Appeared(wire::Appeared {}));
    moved.serve();
    assert_eq!(moved.data().device.expect("a page").forget_label, "");
}

#[test]
fn a_read_only_page_offers_no_backup_settings() {
    let moved = Page::open(wire::BackupStatusResponse {
        frozen: true,
        ..paired()
    })
    .data();
    assert!(moved.rule_choices.is_empty());
    assert!(moved.include_videos_label.is_empty());
    assert!(moved.posture.is_empty() && moved.background_notice.is_empty());
    assert_eq!(
        moved.card.expect("a card").action(),
        wire::BackupCardAction::UsePhone
    );
    let live = Page::open(paired()).data();
    assert_eq!(live.rule_choices.len(), 3);
    assert!(!live.include_videos_label.is_empty());
}

#[test]
fn back_up_now_needs_a_gateway_a_vault_that_has_not_moved_and_no_run_already_going() {
    let tap = wire::backup_home_event::Kind::BackUpNow(wire::backup_home_event::BackUpNow {});
    // NO DEAD PRIMARY: nothing to back up to draws no "Back up now" at all.
    let mut unpaired = Page::open(status(Vec::new()));
    assert_eq!(unpaired.card().action(), wire::BackupCardAction::Pair);
    unpaired.say(tap.clone());
    assert!(unpaired.jobs.is_empty());

    let mut frozen = Page::open(wire::BackupStatusResponse {
        frozen: true,
        ..paired()
    });
    assert_eq!(frozen.card().action(), wire::BackupCardAction::UsePhone);
    frozen.say(tap.clone());
    assert!(frozen.jobs.is_empty());

    let mut running = Page::open(wire::BackupStatusResponse {
        content_confirmed: 7,
        pending_bytes: 380_000_000,
        ..paired()
    });
    running.say(tap.clone());
    running.answered();
    // THE PASS IS THE CONDUCTOR'S: the screen asks it and runs no door of its own.
    assert!(running.jobs.is_empty());
    assert!(running.secrets.conductor().back_up_now_going());
    let card = running.card();
    assert_eq!(card.action(), wire::BackupCardAction::None);
    // BYTES TO GO, while bytes are to move (#1144).
    assert_eq!(
        (card.title.as_str(), card.sentence.as_str()),
        ("Backing up", "380 MB to go.")
    );
    // NO BYTE TOTAL, NO BAR: the spinner stands in, never a bar stuck at zero.
    assert!(card.running && !card.progress_known);
    // A SECOND PRESS ASKS NOTHING MORE: the run is already going.
    running.say(tap.clone());
    assert!(running.jobs.is_empty());
    assert_eq!(
        running.service_takes_the_ask(),
        [wire::pass_asked::Ask::BackUpNow],
        "one ask for two presses"
    );
    // NOTHING LEFT TO MOVE is said plainly, never "0 bytes to go" while it runs.
    let mut whole = Page::open(paired());
    whole.say(tap);
    whole.answered();
    assert_eq!(whole.card().sentence, "Sending your vault to Home laptop.");
}

#[test]
fn a_run_with_a_byte_total_draws_a_bar_of_what_a_gateway_has_acknowledged() {
    let tap = wire::backup_home_event::Kind::BackUpNow(wire::backup_home_event::BackUpNow {});
    let mut running = Page::open(wire::BackupStatusResponse {
        total_bytes: 5_000_000_000,
        confirmed_bytes: 4_600_000_000,
        pending_bytes: 412_000_000,
        content_confirmed: 7,
        photos_total: 156,
        photos_held: 119,
        waiting: waiting(&[(wire::WaitReason::Wifi, 37)]),
        ..paired()
    });
    // NOT RUNNING: no bar, whatever the bytes say.
    let idle = running.card();
    assert!(!idle.running && !idle.progress_known && idle.progress_fraction == 0.0);
    running.say(tap.clone());
    running.answered();
    let card = running.card();
    assert_eq!(
        card.sentence,
        "119 of 156 photos are backed up. The rest are waiting for Wi-Fi."
    );
    assert!(card.progress_known);
    assert!((card.progress_fraction - 0.92).abs() < 1e-6);
    assert_eq!(card.tone(), wire::BackupMarkTone::Working);

    // MORE ACKNOWLEDGED THAN COUNTED never overshoots the bar.
    let mut over = Page::open(wire::BackupStatusResponse {
        total_bytes: 1_000,
        confirmed_bytes: 2_000,
        pending_bytes: 1,
        ..paired()
    });
    over.say(tap);
    over.answered();
    assert_eq!(over.card().progress_fraction, 1.0);
}

#[test]
fn a_run_that_ends_is_re_read_because_what_it_moved_is_the_lines_to_say() {
    let mut page = Page::open(wire::BackupStatusResponse {
        content_confirmed: 7,
        ..paired()
    });
    page.say(wire::backup_home_event::Kind::BackUpNow(
        wire::backup_home_event::BackUpNow {},
    ));
    assert!(
        page.timers
            .contains(&(super::home::PROGRESS_TIMER_NAME.to_owned(), true))
    );
    // THE SERVICE TAKES THE ASK and the run goes; the screen still draws it.
    assert_eq!(
        page.service_takes_the_ask(),
        [wire::pass_asked::Ask::BackUpNow]
    );
    assert!(!page.secrets.conductor().back_up_now_going());
    let reads = page.reads();
    page.set_status(wire::BackupStatusResponse {
        total_bytes: 1_000_000,
        confirmed_bytes: 1_000_000,
        ..paired()
    });
    // THE LEDGER MOVES when the run ends: the screen reads again and stops drawing a run.
    page.send(E::DataChanged(wire::DataChanged {
        tables: vec!["backup".to_owned()],
    }));
    assert_eq!(page.reads(), reads + 1);
    assert!(!page.card().running);
    assert_eq!(page.line().detail, "All 1.0 MB is backed up.");
    assert!(
        page.timers
            .contains(&(super::home::PROGRESS_TIMER_NAME.to_owned(), false))
    );
}

#[test]
fn an_open_page_is_drawn_again_each_minute_and_reads_nothing_for_it() {
    let clock = |on| (super::home::CLOCK_TIMER.to_owned(), on);
    let tick = || {
        E::TimerFired(wire::TimerFired {
            timer: super::home::CLOCK_TIMER.to_owned(),
        })
    };
    let mut page = Page::open(paired());
    let asked = |page: &Page| {
        page.timers
            .iter()
            .filter(|one| **one == clock(true))
            .count()
    };
    assert_eq!(asked(&page), 1);
    let reads = page.reads();
    let before = page.card();
    page.fake.clock_ms.set(Some(NOW + 10 * MINUTE));
    page.send(tick());
    assert_eq!((asked(&page), page.reads()), (2, reads));
    assert_ne!(page.card(), before);
    page.send(E::Lifecycle(wire::AppLifecycle {
        foreground: false,
        ..Default::default()
    }));
    page.send(tick());
    assert_eq!(asked(&page), 2, "a page behind another app stands still");
}

#[test]
fn a_run_that_is_going_is_re_read_as_it_goes_and_nothing_else_is() {
    let mut page = Page::open(paired());
    // A TICK WITH NO RUN reads nothing and starts no timer.
    let reads = page.reads();
    let timers = page.timers.len();
    page.send(E::TimerFired(wire::TimerFired {
        timer: super::home::PROGRESS_TIMER_NAME.to_owned(),
    }));
    assert_eq!((page.reads(), page.timers.len()), (reads, timers));
    // A TICK WHILE ONE GOES reads once more and asks for the next.
    page.say(wire::backup_home_event::Kind::BackUpNow(
        wire::backup_home_event::BackUpNow {},
    ));
    let reads = page.reads();
    page.send(E::TimerFired(wire::TimerFired {
        timer: super::home::PROGRESS_TIMER_NAME.to_owned(),
    }));
    assert_eq!(page.reads(), reads + 1);
    assert_eq!(
        page.timers.last(),
        Some(&(super::home::PROGRESS_TIMER_NAME.to_owned(), true))
    );
    // ANOTHER TIMER is not this one.
    page.send(E::TimerFired(wire::TimerFired {
        timer: "other".to_owned(),
    }));
    assert_eq!(page.reads(), reads + 1);
}

#[test]
fn an_open_screen_re_reads_when_a_pass_it_did_not_start_moves_the_line() {
    // A VIDEO THE WALKER IMPORTED and a pass backed up while the screen stood
    // open: Home read the new size while this screen kept the old one.
    let sized = |size| wire::BackupStatusResponse {
        total_bytes: size,
        confirmed_bytes: size,
        ..paired()
    };
    let mut page = Page::open(sized(59 * MB));
    assert_eq!(page.line().detail, "All 59.0 MB is backed up.");
    page.set_status(sized(60 * MB));
    let reads = page.reads();
    page.send(E::DataChanged(wire::DataChanged {
        tables: vec!["backup".to_owned()],
    }));
    assert_eq!(page.reads(), reads + 1);
    assert_eq!(page.line().detail, "All 60.0 MB is backed up.");
}

#[test]
fn a_read_that_fails_is_a_failure_and_a_refresh_that_fails_keeps_what_was_read() {
    let page = Page::over(paired());
    *page.fake.status.borrow_mut() = None;
    let mut page = page;
    page.send(E::Appeared(wire::Appeared {}));
    page.serve();
    let state = page.state();
    assert!(state.body.is_none());
    let Some(wire::page_state::State::Failed(failure)) = state.page.and_then(|page| page.state)
    else {
        panic!("a failed read is a failure");
    };
    assert!(!failure.sentence.is_empty() && !failure.remedy.is_empty());
    // Retry reads again.
    page.set_status(paired());
    page.say(wire::backup_home_event::Kind::Retry(
        wire::backup_home_event::Retry {},
    ));
    page.serve();
    assert_eq!(page.data().destinations.len(), 1);
    // A refresh that fails keeps the last reading, under the one sentence.
    *page.fake.status.borrow_mut() = None;
    page.send(E::DataChanged(wire::DataChanged { tables: vec![] }));
    assert_eq!(page.data().destinations.len(), 1);
    let shown = page.state().page.expect("a page");
    assert!(shown.state.is_none(), "what was read stays");
    let note = shown.note.expect("a note over what is shown");
    assert_eq!(
        note.sentence,
        crate::strings::shared::read_refresh_failed(crate::strings::Locale::En)
    );
    // Reading again clears it.
    page.set_status(paired());
    page.send(E::DataChanged(wire::DataChanged { tables: vec![] }));
    assert!(page.state().page.expect("a page").note.is_none());
}

#[test]
fn the_rule_and_the_videos_bit_are_written_as_the_member_set_them() {
    let mut page = Page::open(paired());
    page.say(wire::backup_home_event::Kind::SetIncludeVideos(
        wire::backup_home_event::SetIncludeVideos { include: false },
    ));
    assert!(!page.data().include_videos);
    page.serve();
    // INCLUDED IS STORED AS ABSENCE, so the store holds a key only while the
    // member is spending less than the default.
    assert_eq!(
        page.shell
            .device
            .get(super::rule::INCLUDE_VIDEOS_KEY)
            .map(String::as_str),
        Some("excluded")
    );
    assert_eq!(
        page.service_takes_the_ask(),
        [wire::pass_asked::Ask::RuleChanged]
    );
    page.say(wire::backup_home_event::Kind::RuleChosen(
        wire::backup_home_event::RuleChosen {
            stored: "manual".to_owned(),
        },
    ));
    page.serve();
    assert_eq!(
        page.shell
            .device
            .get(super::rule::RULE_KEY)
            .map(String::as_str),
        Some("manual")
    );
    assert_eq!(
        page.data()
            .rule_choices
            .iter()
            .map(|choice| choice.picked)
            .collect::<Vec<_>>(),
        vec![false, false, true]
    );
    // AN UNKNOWN WORD IS THE DEFAULT, never a throw.
    page.say(wire::backup_home_event::Kind::RuleChosen(
        wire::backup_home_event::RuleChosen {
            stored: "everything".to_owned(),
        },
    ));
    assert!(page.data().rule_choices[0].picked);
}

#[test]
fn what_this_phone_kept_comes_back_when_the_screen_opens_again() {
    let mut page = Page::over(paired());
    page.shell.device.insert(
        super::rule::INCLUDE_VIDEOS_KEY.to_owned(),
        "excluded".to_owned(),
    );
    page.shell
        .device
        .insert(super::rule::RULE_KEY.to_owned(), "manual".to_owned());
    page.send(E::Appeared(wire::Appeared {}));
    page.serve();
    let data = page.data();
    assert!(!data.include_videos);
    assert!(data.rule_choices[2].picked);
}

#[test]
fn forgetting_asks_nothing_reaches_only_a_gateway_the_screen_draws_and_says_whether_it_will_refuse_this_phone()
 {
    let forget = |id: &str| {
        wire::backup_home_event::Kind::ForgetDestination(
            wire::backup_home_event::ForgetDestination {
                gateway_id: id.to_owned(),
            },
        )
    };
    let asked = |page: &Page| page.jobs.clone();
    let mut page = Page::open(paired());
    page.say(forget("gw-9"));
    assert!(asked(&page).is_empty());
    page.say(forget("gw-1"));
    assert_eq!(asked(&page), vec!["backup.forget:gw-1"]);
    let answer = |forgotten, revoked| {
        Some(wire::response::Kind::ForgetDestination(
            wire::ForgetDestinationResponse {
                forgotten,
                revoked,
                forget_token: None,
            },
        ))
    };
    page.set_status(status(Vec::new()));
    let reads = page.reads();
    page.answer_job(answer(true, true));
    // RE-READ, and the gateway's refusal of this phone said.
    assert_eq!(page.reads(), reads + 1);
    assert_eq!(
        said(&page.data()),
        "Forgot Home laptop. It can no longer reach this phone’s vault."
    );
    assert!(page.data().destinations.is_empty());

    // AN UNNAMED GATEWAY is "Your backup device", and NOT TOLD: the token stays
    // live there, so the member is told how to end it.
    let mut page = Page::open(status(vec![nas()]));
    page.say(forget("gw-2"));
    page.answer_job(answer(true, false));
    assert_eq!(
        said(&page.data()),
        fill(
            &words::backup_forgotten_not_revoked(EN),
            &[("name", "Your backup device")]
        )
    );
    assert!(!words::backup_forgotten_not_revoked(EN).contains("centraid-gateway"));

    let mut page = Page::open(paired());
    page.say(forget("gw-1"));
    page.answer_job(answer(false, false));
    assert_eq!(
        said(&page.data()),
        "Couldn’t forget Home laptop. Try again."
    );
    // No answer at all (no core, a refusal) is not forgotten.
    let mut page = Page::open(paired());
    page.say(forget("gw-1"));
    page.answer_job(None);
    assert_eq!(
        said(&page.data()),
        "Couldn’t forget Home laptop. Try again."
    );
}

#[test]
fn a_device_page_shows_the_forget_working_and_the_list_says_what_happened() {
    let mut page = Page::open(paired());
    let gateway_id = "gw-1".to_owned();
    page.say(wire::backup_home_event::Kind::ForgetDestination(
        wire::backup_home_event::ForgetDestination {
            gateway_id: gateway_id.clone(),
        },
    ));
    page.say(wire::backup_home_event::Kind::ForgetDestination(
        wire::backup_home_event::ForgetDestination { gateway_id },
    ));
    assert_eq!(page.jobs.len(), 1, "asked once while it works");

    let mut list = Page::open(status(Vec::new()));
    list.say(wire::backup_home_event::Kind::Forgot(
        wire::backup_home_event::Forgot {
            label: "Home laptop".to_owned(),
            revoked: true,
            from_settings: false,
        },
    ));
    assert_eq!(
        said(&list.data()),
        "Forgot Home laptop. It can no longer reach this phone’s vault."
    );
}

#[test]
fn a_page_inside_settings_goes_back_there_and_hears_only_its_own_news() {
    let mut page = Page::open(paired());
    assert_eq!(page.data().back_label, "");
    page.screen = home::build(&routes::from_settings(), &page.secrets).expect("the screen builds");
    page.send(E::Appeared(wire::Appeared {}));
    page.serve();
    let data = page.data();
    assert_eq!(data.back_label, "Settings");
    assert_eq!(
        data.destinations[0].open,
        Some(routes::device("gw-1", true))
    );
    let news = |from_settings| {
        wire::backup_home_event::Kind::Paired(wire::backup_home_event::Paired {
            label: "Home laptop".to_owned(),
            from_settings,
        })
    };
    page.say(news(false));
    assert_eq!(said(&page.data()), "");
    page.say(news(true));
    assert_eq!(said(&page.data()), "Paired with Home laptop");
}

#[test]
fn after_a_forget_the_page_says_who_keeps_which_copy() {
    let forgotten = |last_ack_ms| wire::BackupStatusResponse {
        forgotten: Some(wire::ForgottenGateway {
            label: "Study computer".to_owned(),
            last_ack_ms,
        }),
        ..status(Vec::new())
    };
    let today = Page::open(forgotten(Some(NOW - 2 * MINUTE)));
    let card = today.card();
    assert_eq!(card.title, "Not backing up");
    assert_eq!(card.sentence, "Study computer keeps the copy from today.");
    assert_eq!(card.action_label, "Pair a backup device");
    assert_eq!(today.line().status, "Not backing up");

    let older = Page::open(forgotten(Some(NOW - 9 * DAY))).card();
    assert_eq!(
        older.sentence,
        "Study computer keeps the copy from Sat 12 Sep."
    );
    let never = Page::open(forgotten(None)).card();
    assert_eq!(never.title, "Not backed up yet");
}

#[test]
fn photos_still_coming_in_are_one_count_on_home_and_backup() {
    let coming = wire::BackupStatusResponse {
        discovery_pending: 135,
        photos_total: 156,
        photos_held: 21,
        ..steady()
    };
    let page = Page::open(coming);
    assert_eq!(page.line().status, "21 of 156 photos backed up");
    assert_eq!(page.card().sentence, "21 of 156 photos are backed up.");
    let photos = |status: &wire::BackupStatusResponse| line::photos_coming(EN, &reading(status));
    let mut status = page.fake.status.borrow().clone().expect("a status");
    assert_eq!(photos(&status).as_deref(), Some("21 of 156 photos"));
    status.destinations.clear();
    status.photos_held = 0;
    assert_eq!(photos(&status).as_deref(), Some("21 of 156 photos"));
    status.discovery_pending = 0;
    assert_eq!(photos(&status), None, "all of them are in");
}

#[test]
fn photos_explain_a_stalled_import_without_blaming_unrelated_backup_waits() {
    let mut status = wire::BackupStatusResponse {
        photos_total: 3,
        discovery_pending: 1,
        waiting: waiting(&[(wire::WaitReason::LibraryUnreadable, 1)]),
        ..Default::default()
    };
    let subtitle = |status: &wire::BackupStatusResponse| line::photos_coming(EN, &reading(status));
    assert_eq!(subtitle(&status).as_deref(), Some("2 of 3 photos"));
    status.discovery_unreadable = 1;
    assert_eq!(subtitle(&status).as_deref(), Some("Couldn’t read 1 photo"));
    status.discovery_pending = 2;
    assert_eq!(subtitle(&status).as_deref(), Some("1 of 3 photos"));
    status.discovery_unreadable = 2;
    assert_eq!(subtitle(&status).as_deref(), Some("Couldn’t read 2 photos"));
    status.discovery_pending = 1_001;
    status.discovery_unreadable = 1_001;
    status.photos_total = 1_002;
    assert_eq!(
        subtitle(&status).as_deref(),
        Some("Couldn’t read 1,001 photos")
    );
    status.destinations = steady().destinations;
    status.photos_held = 1;
    assert_eq!(subtitle(&status).as_deref(), Some("1 of 1,002 photos"));
    status.discovery_pending = 0;
    assert_eq!(subtitle(&status), None);
}

// ---- the recovery key ----------------------------------------------------

#[test]
fn a_key_whose_words_are_elsewhere_is_never_offered_and_says_so() {
    let mut page = Page::over(steady());
    page.shell.device.remove(secrets::LOCAL_WORDS);
    page.send(E::Appeared(wire::Appeared {}));
    page.serve();
    let data = page.data();
    assert!(!data.key_heading.is_empty());
    assert!(data.key_prompt.is_none());
    assert_eq!(data.key_show_label, "");
    assert_eq!(data.key_show, None);
    assert_eq!(data.key_summary, "Its words aren’t on this phone");
}

fn pair_of(page: &Page) -> (bool, String, bool, String, String, bool) {
    let data = page.data();
    (
        data.key_warning,
        data.key_line,
        data.key_synced,
        data.key_show_label,
        data.key_sync_label,
        !data.key_heading.is_empty(),
    )
}

#[test]
fn a_key_in_the_keychain_is_not_called_saved_and_the_way_to_the_words_stays() {
    let page = Page::open(paired());
    let data = page.data();
    assert_eq!(data.key_heading, words::backup_key_heading(EN));
    assert_eq!(
        data.key_line,
        "Syncs if iCloud Keychain is on. Save a copy to be safe."
    );
    assert_eq!(data.key_summary, "Syncs if iCloud Keychain is on");
    assert!(data.key_warning, "no phone says iCloud Keychain is on");
    assert_eq!(data.key_show_label, words::backup_key_show(EN));
    assert_eq!(data.key_show, Some(routes::show_key()));
    assert_eq!(data.key_sync_label, "Keep my key off iCloud Keychain");
    assert!(data.key_synced);
}

#[test]
fn a_key_on_this_phone_alone_is_a_warning_until_the_member_says_they_saved_a_copy() {
    let mut page = Page::over(paired());
    page.shell.synced.remove(secrets::SEED_KEY);
    page.shell
        .device
        .insert(secrets::LOCAL_SEED.to_owned(), SEED.to_owned());
    page.send(E::Appeared(wire::Appeared {}));
    page.serve();
    let data = page.data();
    assert!(data.key_warning);
    assert_eq!(data.key_line, words::backup_key_phone_only(EN));
    assert_eq!(data.key_sync_label, "Sync my key with iCloud Keychain");
    assert!(!data.key_synced);

    let mut saved = Page::over(paired());
    saved.shell.synced.remove(secrets::SEED_KEY);
    saved
        .shell
        .device
        .insert(secrets::LOCAL_SEED.to_owned(), SEED.to_owned());
    saved
        .shell
        .device
        .insert(secrets::WORDS_SAVED.to_owned(), "1".to_owned());
    saved.send(E::Appeared(wire::Appeared {}));
    saved.serve();
    let data = saved.data();
    assert!(!data.key_warning);
    assert_eq!(data.key_line, words::backup_key_phone_only_saved(EN));

    // NO KEYCHAIN AT ALL: nothing to move it to, so no link.
    let mut none = Page::over(paired());
    none.shell.synced_accepts = false;
    none.shell.synced.remove(secrets::SEED_KEY);
    none.shell
        .device
        .insert(secrets::LOCAL_SEED.to_owned(), SEED.to_owned());
    none.send(E::Appeared(wire::Appeared {}));
    none.serve();
    assert_eq!(none.data().key_sync_label, "");

    // A KEY THAT CAME THROUGH THE KEYCHAIN has no words here to show.
    let mut through = Page::over(paired());
    through.shell.device.remove(secrets::LOCAL_WORDS);
    through.send(E::Appeared(wire::Appeared {}));
    through.serve();
    let data = through.data();
    assert_eq!(data.key_show_label, "");
    assert_eq!(data.key_show, None);
}

#[test]
fn android_says_when_the_key_comes_back_and_never_that_google_has_it() {
    let mut page = Page::over(paired());
    page.env.platform = "android".to_owned();
    page.send(E::Appeared(wire::Appeared {}));
    page.serve();
    let data = page.data();
    assert_eq!(
        data.key_line,
        "Syncs if Google backup is on, for setting up a new phone. Save a copy to be safe."
    );
    assert_eq!(data.key_summary, "Syncs if Google backup is on");
    assert!(data.key_warning);
    assert_eq!(data.key_sync_label, "Keep my key off Google backup");
}

#[test]
fn a_saved_copy_is_what_ends_the_warning_for_a_key_that_syncs() {
    let mut page = Page::over(paired());
    page.shell
        .device
        .insert(secrets::WORDS_SAVED.to_owned(), "1".to_owned());
    page.send(E::Appeared(wire::Appeared {}));
    page.serve();
    let data = page.data();
    assert!(!data.key_warning);
    assert_eq!(data.key_summary, "Saved elsewhere");
    assert_eq!(
        data.key_line,
        "Syncs if iCloud Keychain is on. You also saved a copy."
    );
}

#[test]
fn android_never_says_google_holds_a_key_it_does_not_carry() {
    let mut page = Page::over(paired());
    page.env.platform = "android".to_owned();
    page.shell.synced_accepts = false;
    page.send(E::Appeared(wire::Appeared {}));
    page.serve();
    let data = page.data();
    assert!(data.key_synced, "the phone's own store still holds it");
    assert_eq!(data.key_line, words::backup_key_phone_only(EN));
    assert_eq!(data.key_summary, "Only on this phone");
    assert!(data.key_warning);
}

#[test]
fn a_phone_holding_no_key_draws_no_section_at_all() {
    let mut page = Page::over(paired());
    page.shell.synced.clear();
    page.shell.device.remove(secrets::LOCAL_WORDS);
    page.send(E::Appeared(wire::Appeared {}));
    page.serve();
    let (warning, line, _, show, sync, heading) = pair_of(&page);
    assert!(!warning && !heading);
    assert_eq!((line.as_str(), show.as_str(), sync.as_str()), ("", "", ""));
}

#[test]
fn moving_the_key_asks_only_for_a_real_move_and_says_when_the_keychain_refused() {
    let set = |on: bool| {
        wire::backup_home_event::Kind::SetKeySync(wire::backup_home_event::SetKeySync { on })
    };
    let moved = |page: &mut Page, on: bool| {
        page.say(set(on));
        page.say(wire::backup_home_event::Kind::KeyMoveConfirmed(
            wire::backup_home_event::KeyMoveConfirmed {},
        ));
    };
    // ALREADY THERE: nothing to do.
    let mut page = Page::open(paired());
    page.say(set(true));
    assert!(page.effects.is_empty());
    // Off the keychain: the seed leaves the synchronised store and stays here.
    moved(&mut page, false);
    page.serve();
    assert_eq!(page.others_redrawn, 1, "Backup says where the key is too");
    assert!(!page.shell.synced.contains_key(secrets::SEED_KEY));
    assert_eq!(
        page.shell
            .device
            .get(secrets::LOCAL_SEED)
            .map(String::as_str),
        Some(SEED)
    );
    let data = page.data();
    assert!(!data.key_synced && said(&data).is_empty() && data.key_warning);
    assert_eq!(data.key_sync_label, "Sync my key with iCloud Keychain");
    // And back in: the device copy goes, so there is one seed and not two.
    moved(&mut page, true);
    page.serve();
    assert_eq!(
        page.shell.synced.get(secrets::SEED_KEY).map(String::as_str),
        Some(SEED)
    );
    assert!(!page.shell.device.contains_key(secrets::LOCAL_SEED));
    assert!(page.data().key_synced);

    // A KEYCHAIN THAT REFUSES says so, and the key stays on this phone.
    let mut refusing = Page::open(paired());
    moved(&mut refusing, false);
    refusing.serve();
    refusing.shell.synced_works = false;
    moved(&mut refusing, true);
    refusing.serve();
    let data = refusing.data();
    assert!(!data.key_synced);
    assert_eq!(said(&data), "Couldn’t update iCloud Keychain. Try again.");
}

#[test]
fn a_foreground_return_reads_the_stores_again() {
    let mut page = Page::open(paired());
    assert!(page.data().key_synced);
    // The keychain was turned off elsewhere meanwhile.
    page.shell.synced.remove(secrets::SEED_KEY);
    page.shell
        .device
        .insert(secrets::LOCAL_SEED.to_owned(), SEED.to_owned());
    page.send(E::Lifecycle(wire::AppLifecycle {
        foreground: true,
        ..Default::default()
    }));
    page.serve();
    assert!(!page.data().key_synced);
    // Going to the background reads nothing.
    let reads = page.reads();
    page.send(E::Lifecycle(wire::AppLifecycle {
        foreground: false,
        ..Default::default()
    }));
    assert_eq!(page.reads(), reads);
    assert!(page.effects.is_empty());
}

#[test]
fn nothing_the_screen_says_carries_the_words_themselves() {
    let page = Page::open(paired());
    let encoded = page.data().encode_to_vec();
    let text = String::from_utf8_lossy(&encoded);
    assert!(!text.contains("abandon"));
    assert!(!text.contains(SEED));
}

// ---- a gateway that moved -------------------------------------------------

/// A reading in which the laptop's items wait for a backup device that does not answer.
fn lost() -> wire::BackupStatusResponse {
    wire::BackupStatusResponse {
        content_confirmed: 4,
        waiting: waiting(&[(wire::WaitReason::Gateway, 6)]),
        ..paired()
    }
}

/// The `BrowseGateways` effects among `effects`, in order, as their `on`.
fn browses(effects: &[wire::Effect]) -> Vec<bool> {
    effects
        .iter()
        .filter_map(|effect| match &effect.kind {
            Some(wire::effect::Kind::BrowseGateways(browse)) => Some(browse.on),
            _ => None,
        })
        .collect()
}

fn sighted(gw: &str, addresses: &[&str]) -> E {
    E::EffectResult(wire::EffectResult {
        effect_id: 0,
        outcome: Some(wire::effect_result::Outcome::GatewaysSighted(
            wire::GatewaysSighted {
                sightings: vec![wire::GatewaySighting {
                    service_name: "centraid-gateway".to_owned(),
                    txt: [("gw".to_owned(), gw.to_owned())].into(),
                    addresses: addresses.iter().map(|a| (*a).to_owned()).collect(),
                }],
            },
        )),
    })
}

fn kept(refreshed: bool) -> Option<wire::response::Kind> {
    Some(wire::response::Kind::RefreshDestination(
        wire::RefreshDestinationResponse {
            refreshed,
            ..Default::default()
        },
    ))
}

#[test]
fn a_gateway_the_core_cannot_reach_is_browsed_for_and_one_that_answers_is_not() {
    // ITEMS WAIT FOR A BACKUP DEVICE that does not answer: the browse begins with the page.
    let page = Page::open(lost());
    assert_eq!(browses(&page.effects), [true]);
    // A gateway that answers, a vault with none paired and a vault that moved are not browsed for.
    for status in [
        paired(),
        status(Vec::new()),
        wire::BackupStatusResponse {
            frozen: true,
            ..lost()
        },
    ] {
        assert!(browses(&Page::open(status).effects).is_empty());
    }
}

#[test]
fn rediscovery_matches_by_identity_asks_the_core_and_stops_on_a_kept_address() {
    let mut paired = lost();
    paired.destinations[0].gateway_id = "a1b2c3d4".to_owned();
    let mut page = Page::open(paired.clone());
    assert_eq!(browses(&page.effects), [true]);
    page.effects.clear();
    // A gateway of another identity, at an address: nothing is offered.
    page.send(sighted("ffffffff", &["192.168.1.99:7443"]));
    assert!(page.jobs.is_empty());
    // The paired one, by its id, at a new address (the recorded one is not offered again).
    page.send(sighted(
        "A1B2C3D4",
        &["192.168.1.20:7443", "192.168.1.77:7443"],
    ));
    assert_eq!(page.jobs, ["refresh:a1b2c3d4"]);
    // THE CORE REFUSED the address (nothing answered as that gateway): the browse goes on.
    page.answer_job(kept(false));
    assert!(browses(&page.effects).is_empty());
    // A later window finds it and the core keeps the address: the browse ends, once.
    page.send(sighted("a1b2c3d4", &["192.168.1.78:7443"]));
    assert_eq!(page.jobs, ["refresh:a1b2c3d4"]);
    page.answer_job(kept(true));
    assert_eq!(browses(&page.effects), [false]);
    // IT IS NOT BROWSED FOR AGAIN while the page stays open, though the pass has not reached it yet.
    page.effects.clear();
    page.send(E::DataChanged(wire::DataChanged {
        tables: vec!["backup".to_owned()],
    }));
    assert!(browses(&page.effects).is_empty());
    // A page opened anew looks again.
    page.send(E::Lifecycle(wire::AppLifecycle {
        foreground: true,
        ..Default::default()
    }));
    assert_eq!(browses(&page.effects), [true]);
}

#[test]
fn a_browse_ends_when_the_gateway_answers_the_app_leaves_the_front_or_the_page_is_left() {
    // THE PASS REACHED IT: the next read has nothing waiting for a gateway, and the browse ends.
    let mut page = Page::open(lost());
    page.effects.clear();
    page.set_status(paired());
    page.send(E::DataChanged(wire::DataChanged {
        tables: vec!["backup".to_owned()],
    }));
    assert_eq!(browses(&page.effects), [false]);

    // THE APP LEAVES THE FRONT: a browse is foreground work, and comes back with the front.
    let mut page = Page::open(lost());
    page.effects.clear();
    page.send(E::Lifecycle(wire::AppLifecycle {
        foreground: false,
        ..Default::default()
    }));
    assert_eq!(browses(&page.effects), [false]);
    page.effects.clear();
    page.send(E::DataChanged(wire::DataChanged { tables: vec![] }));
    assert!(
        browses(&page.effects).is_empty(),
        "nothing browses in the background"
    );
    page.send(E::Lifecycle(wire::AppLifecycle {
        foreground: true,
        ..Default::default()
    }));
    assert_eq!(browses(&page.effects), [true]);

    // THE PAGE IS LEFT.
    let mut page = Page::open(lost());
    page.effects.clear();
    page.send(E::Left(wire::Left {}));
    assert_eq!(browses(&page.effects), [false]);
}

// ---- what the doors are asked ---------------------------------------------

#[test]
fn a_forget_names_the_gateway_and_its_answer_finds_it_by_tag() {
    use centraid_core::screens::VaultRequest;
    let VaultRequest::ForgetDestination(forget) = doors::forget_request("gw-7") else {
        panic!("a forget");
    };
    assert_eq!(forget.gateway_id, "gw-7");
    assert_eq!(doors::forget_tag("gw-7"), "backup.forget:gw-7");
    // A tag this screen did not ask is not its answer.
    assert_eq!(doors::done("other", &[]), None);
    // A refusal, or bytes that are not an answer, are not forgotten.
    let refused = wire::VaultCalled {
        response: Vec::new(),
        error: Some(centraid_api_proto::core_v1::Error::default()),
    };
    assert_eq!(
        doors::done("backup.forget:gw-7", &refused.encode_to_vec()),
        Some(doors::Done::Forgot {
            gateway_id: "gw-7".to_owned(),
            forgotten: false,
            revoked: false,
            forget_token: None,
        })
    );
    assert_eq!(
        doors::done("backup.forget:gw-7", b"\xff\xff"),
        Some(doors::Done::Forgot {
            gateway_id: "gw-7".to_owned(),
            forgotten: false,
            revoked: false,
            forget_token: None,
        })
    );
}

#[test]
fn a_shell_that_cannot_give_the_phones_settings_gives_the_defaults_and_the_page_still_opens() {
    let mut page = Page::over(paired());
    page.send(E::Appeared(wire::Appeared {}));
    let at = page
        .effects
        .iter()
        .position(|effect| matches!(effect.kind, Some(wire::effect::Kind::Secrets(_))))
        .expect("the stores are asked for");
    page.effects.remove(at);
    page.send(E::EffectResult(wire::EffectResult {
        effect_id: 0,
        outcome: Some(wire::effect_result::Outcome::Failed(
            wire::EffectFailed::default(),
        )),
    }));
    let data = page.data();
    // THE CONSERVATIVE DEFAULTS: Wi-Fi only, videos included, and no key section
    // for a key nobody could read.
    assert!(data.rule_choices[0].picked);
    assert!(data.include_videos);
    assert_eq!(data.key_heading, "");
}

#[test]
fn the_screens_two_hand_offs_are_routes_the_shell_pushes() {
    assert_eq!(routes::home().screen, "backup.home");
    assert!(matches!(
        routes::home().args,
        Some(wire::route::Args::BackupHome(_))
    ));
    assert_eq!(routes::add_destination(false).screen, "pair.laptop");
    assert_eq!(routes::show_key().screen, "words.show");
}

// ---- the backup, per class and in bytes (#1144, #1209) ---------------------

const GB: u64 = 1_000_000_000;
const MB: u64 = 1_000_000;

fn class(
    which: wire::BackupClass,
    backed_up: bool,
    total: u64,
    held: u64,
    waiting_for: &[(wire::WaitReason, u64)],
) -> wire::ClassStatus {
    wire::ClassStatus {
        class: which as i32,
        backed_up,
        owed: total - held,
        total,
        held,
        waiting: waiting(waiting_for),
    }
}

/// The design's backed-up phone: 1,240 previews and 1,282 originals, all held.
fn all_held() -> Vec<wire::ClassStatus> {
    use wire::BackupClass as C;
    vec![
        class(C::Records, true, 0, 0, &[]),
        class(C::Thumbnails, true, 1_240, 1_240, &[]),
        class(C::Originals, true, 1_282, 1_282, &[]),
    ]
}

/// One device holding `classes`, which is then also what every device holds: 5.0 GB, all of it
/// acknowledged.
fn with_classes(classes: Vec<wire::ClassStatus>) -> wire::BackupStatusResponse {
    let missing: u64 = classes
        .iter()
        .filter(|row| row.class == wire::BackupClass::Originals as i32)
        .map(|row| row.total - row.held)
        .sum();
    wire::BackupStatusResponse {
        photos_total: 1_240,
        photos_held: 1_240 - missing,
        destinations: vec![wire::Destination {
            held_bytes: 5_100 * MB,
            classes: classes.clone(),
            ..home_laptop()
        }],
        classes,
        total_bytes: 5 * GB,
        confirmed_bytes: 5 * GB,
        ..status(Vec::new())
    }
}

#[test]
fn records_not_yet_held_never_read_all_backed_up() {
    use wire::BackupClass as C;
    // A snapshot was taken and no device holds it yet: the acknowledgement is older than the vault.
    let mut classes = all_held();
    classes[0].backed_up = false;
    let waiting = with_classes(classes);
    assert_eq!(waiting.content_total, waiting.content_confirmed);
    let mut page = Page::open(waiting.clone());
    let data = page.data();
    let line = page.line();
    assert_eq!(line.sentence, "Records backed up 2 minutes ago.");
    assert!(
        !line
            .accessibility_label
            .contains("All 5.0 GB is backed up. ")
    );
    assert_eq!(line.status, "Records backed up 2 minutes ago");
    assert_eq!(line.tone, Tone::Attention as i32);
    assert_eq!(
        (data.apps[0].status.as_str(), data.apps[0].attention),
        ("Waiting", true)
    );

    // Only a later acknowledgement of the records clears it.
    let mut acknowledged = waiting;
    acknowledged.classes[0].backed_up = true;
    acknowledged.destinations[0].classes[0].backed_up = true;
    acknowledged.acked_at_ms = Some(NOW);
    acknowledged.last_snapshot_ms = Some(NOW);
    page.set_status(acknowledged);
    page.send(E::DataChanged(Default::default()));
    let line = page.line();
    assert_eq!(line.sentence, "Backed up just now.");
    assert_eq!(line.detail, "All 5.0 GB is backed up.");
    let _ = C::Records;
}

#[test]
fn the_line_totals_the_backup_in_bytes() {
    let detail = |status| Page::open(status).line().detail;
    let line = Page::open(with_classes(all_held())).line();
    assert_eq!(line.detail, "All 5.0 GB is backed up.");
    assert!(line.accessibility_label.contains("All 5.0 GB is backed up"));

    // CATCHING UP says how far, in one unit.
    assert_eq!(
        detail(wire::BackupStatusResponse {
            confirmed_bytes: 4_600 * MB,
            ..with_classes(all_held())
        }),
        "4.6 of 5.0 GB is backed up."
    );

    // VIDEOS LEFT OUT are said apart, never read as missing.
    assert_eq!(
        detail(wire::BackupStatusResponse {
            total_bytes: 4_500 * MB,
            confirmed_bytes: 4_500 * MB,
            left_out_items: 37,
            left_out_bytes: 8_400 * MB,
            ..with_classes(all_held())
        }),
        "All 4.5 GB is backed up. 8.4 GB of videos is left out."
    );

    // NOTHING ACKNOWLEDGED YET says so, with what there is.
    assert_eq!(
        detail(wire::BackupStatusResponse {
            confirmed_bytes: 0,
            ..with_classes(all_held())
        }),
        "5.0 GB, none of it backed up yet."
    );

    // A READING THAT KNOWS NO BYTES says none, and names no class.
    assert_eq!(detail(paired()), "");
    let bare = Page::open(paired()).data();
    assert!(bare.apps.is_empty() && bare.apps_heading.is_empty());
}

#[test]
fn in_this_backup_has_one_row_per_class_in_the_order_records_previews_originals() {
    let data = Page::open(with_classes(all_held())).data();
    assert_eq!(data.apps_heading, "What’s backed up");
    let drawn: Vec<(&str, &str, &str)> = data
        .apps
        .iter()
        .map(|row| (row.name.as_str(), row.detail.as_str(), row.status.as_str()))
        .collect();
    assert_eq!(
        drawn,
        [
            ("Records", "Last backup 2 minutes ago", "Backed up"),
            ("Photo previews", "1,240 previews", "Backed up"),
            ("Photos and files", "1,240 photos", "Backed up"),
        ]
    );
    assert_eq!(
        data.apps
            .iter()
            .map(|row| (row.app_id.as_str(), row.icon_key.as_str()))
            .collect::<Vec<_>>(),
        [
            ("records", "FileText"),
            ("previews", "Grid"),
            ("originals", "Image")
        ]
    );
    assert!(
        data.apps
            .iter()
            .all(|row| !row.attention && row.note.is_empty())
    );
    assert_eq!(
        data.apps[1].accessibility_label,
        "Photo previews. 1,240 previews. Backed up"
    );
    // NO SECOND LIST of what is not backed up, and none of it per app.
    // EACH BACKUP DEVICE SAYS WHAT IT HOLDS.
    assert_eq!(row_line(&data.destinations[0]), "Holds 5.1 GB");
}

#[test]
fn a_class_row_says_what_waits_and_never_more_than_was_acknowledged() {
    use wire::BackupClass as C;
    use wire::WaitReason as W;
    let data = Page::open(with_classes(vec![
        class(C::Records, true, 0, 0, &[]),
        class(C::Thumbnails, true, 1_240, 1_240, &[]),
        class(C::Originals, false, 1_282, 1_162, &[(W::Wifi, 120)]),
    ]))
    .data();
    let originals = &data.apps[2];
    assert_eq!(originals.detail, "1,120 of 1,240 photos");
    assert_eq!(originals.note, "Waiting for Wi-Fi");
    assert_eq!(
        (originals.status.as_str(), originals.attention),
        ("Waiting", true)
    );
    assert_eq!(
        originals.accessibility_label,
        "Photos and files. 1,120 of 1,240 photos. Waiting for Wi-Fi. Waiting"
    );
    assert_eq!(data.apps[1].status, "Backed up");

    // PREVIEWS COUNT THEIR OWN: "1,056 of 1,240 previews", waiting for the device or for Wi-Fi.
    let previews = Page::open(with_classes(vec![
        class(C::Records, true, 0, 0, &[]),
        class(C::Thumbnails, false, 1_240, 1_056, &[(W::Gateway, 184)]),
        class(C::Originals, false, 1_282, 1_070, &[(W::Wifi, 212)]),
    ]))
    .data();
    assert_eq!(previews.apps[1].detail, "1,056 of 1,240 previews");
    assert_eq!(previews.apps[1].note, "Waiting for Home laptop");
    assert_eq!(previews.apps[2].note, "Waiting for Wi-Fi");
}

#[test]
fn the_paired_device_reports_its_missing_files_and_their_reasons() {
    use wire::BackupClass as C;
    let mut behind = all_held();
    behind[1] = class(C::Thumbnails, false, 1_240, 1_056, &[]);
    behind[2] = class(C::Originals, false, 1_282, 1_000, &[]);
    behind[0].backed_up = true;
    let mut aggregate = behind.clone();
    aggregate[1].waiting = waiting(&[(wire::WaitReason::Gateway, 184)]);
    aggregate[2].waiting = waiting(&[(wire::WaitReason::Gateway, 282)]);
    let data = Page::open(wire::BackupStatusResponse {
        destinations: vec![wire::Destination {
            classes: behind,
            ..gateway("gw-2", "Office Mac", None, NOW - 2 * DAY, NOW - 2 * DAY)
        }],
        classes: aggregate,
        total_bytes: 5 * GB,
        confirmed_bytes: 5 * GB,
        ..status(Vec::new())
    })
    .data();
    assert_eq!(data.apps[0].status, "Backed up");
    let previews = &data.apps[1];
    assert_eq!(previews.detail, "1,056 of 1,240 previews");
    assert_eq!(previews.note, "Waiting for Office Mac");
    assert_eq!(
        (previews.status.as_str(), previews.attention),
        ("Waiting", true)
    );
    assert_eq!(data.apps[2].note, "Waiting for Office Mac");
}

#[test]
fn what_no_copy_exists_of_is_one_quiet_line_under_backed_up() {
    let card = |photos, videos, files| {
        Page::open(wire::BackupStatusResponse {
            absent_photos: photos,
            absent_videos: videos,
            absent_files: files,
            ..status(vec![home_laptop()])
        })
        .card()
    };
    for (counts, note) in [
        ((0, 0, 0), ""),
        ((0, 1, 0), "1 video wasn’t in this backup."),
        ((0, 2, 0), "2 videos weren’t in this backup."),
        ((1, 0, 0), "1 photo wasn’t in this backup."),
        ((1_200, 0, 0), "1,200 photos weren’t in this backup."),
        ((3, 2, 0), "5 photos and videos weren’t in this backup."),
        ((0, 0, 1), "1 file wasn’t in this backup."),
        ((1, 1, 1), "3 files weren’t in this backup."),
    ] {
        let card = card(counts.0, counts.1, counts.2);
        assert_eq!(card.title, "Backed up", "{counts:?}");
        assert_eq!(card.note, note);
        assert_eq!(card.action(), wire::BackupCardAction::None);
    }
    let behind = Page::open(wire::BackupStatusResponse {
        absent_videos: 2,
        pending_writes: 1,
        ..status(vec![home_laptop()])
    });
    assert_eq!(behind.card().note, "", "only a finished backup lacks it");
}

#[test]
fn a_damaged_backup_record_asks_to_set_up_backup_again_everywhere() {
    let page = Page::open(wire::BackupStatusResponse {
        record_damaged: true,
        first_item_ms: Some(NOW - 40 * DAY),
        ..Default::default()
    });
    let card = page.card();
    assert_eq!(card.title, "Set up backup again");
    assert_eq!(
        card.sentence,
        "This phone can’t read its backup record. Your vault is fine."
    );
    assert_eq!(card.tone(), wire::BackupMarkTone::Attention);
    assert_eq!(card.action(), wire::BackupCardAction::Pair);
    assert_eq!(card.action_label, "Set up backup");
    let data = page.data();
    assert!(data.add_destination.is_some(), "the button opens pairing");
    assert!(data.setup.is_none() && data.options.is_none());
    assert!(data.check_label.is_empty() && data.apps.is_empty());
    let line = page.line();
    assert_eq!(line.sentence, "Backup needs attention");
    assert_eq!(line.status, "Backup needs attention");
    assert_eq!(line.detail, "Set up backup again");
    assert_eq!(line.tone(), Tone::Attention);
}

#[test]
fn videos_left_out_are_the_originals_rows_note() {
    let data = Page::open(wire::BackupStatusResponse {
        left_out_items: 37,
        left_out_bytes: 8_400 * MB,
        ..with_classes(all_held())
    })
    .data();
    let originals = &data.apps[2];
    assert_eq!(originals.note, "37 videos, 8.4 GB, left out");
    assert_eq!(originals.status, "Backed up");
    assert_eq!(
        originals.accessibility_label,
        "Photos and files. 1,240 photos. 37 videos, 8.4 GB, left out. Backed up"
    );
    // WITHOUT BYTES ATTRIBUTED, only the count is said.
    let counted = Page::open(wire::BackupStatusResponse {
        left_out_items: 1,
        left_out_bytes: 0,
        ..with_classes(all_held())
    })
    .data();
    assert_eq!(counted.apps[2].note, "1 video left out");
    assert!(!counted.apps[2].accessibility_label.contains("0 B"));
}

#[test]
fn no_class_rows_before_a_device_is_paired_or_after_the_vault_moved() {
    let unpaired = Page::open(wire::BackupStatusResponse {
        destinations: Vec::new(),
        ..with_classes(all_held())
    })
    .data();
    assert!(unpaired.apps.is_empty() && unpaired.apps_heading.is_empty());
    let moved = Page::open(wire::BackupStatusResponse {
        frozen: true,
        ..with_classes(all_held())
    })
    .data();
    assert!(moved.apps.is_empty());
}

// ---- a restore brings the photos back (#1209, R3) ----------------------------

#[test]
fn a_restore_says_how_far_previews_then_originals_are_back_in_counts_only() {
    let restoring = |previews: (u64, u64), originals: (u64, u64)| {
        let status = wire::BackupStatusResponse {
            restoring: Some(wire::RestoreProgress {
                needs_space: false,
                previews_back: previews.0,
                previews_total: previews.1,
                originals_back: originals.0,
                originals_total: originals.1,
            }),
            ..with_classes(all_held())
        };
        line::line(EN, Some(&reading(&status)), false, false, NOW)
    };
    // THE VAULT IS OPEN, and Home says the previews first.
    let previews = restoring((312, 1_240), (0, 1_282));
    assert_eq!(previews.status, "Restoring previews. 312 of 1,240 back");
    assert_eq!(previews.sentence, "Restoring previews. 312 of 1,240 back.");
    assert_eq!(previews.tone, Tone::Quiet as i32);
    // THEN THE ORIGINALS, once every preview is here.
    let originals = restoring((1_240, 1_240), (410, 1_282));
    assert_eq!(originals.status, "Restoring files. 410 of 1,282 back");
    // BOTH BACK: the line is the backup's own again, and no restore is said.
    let done = restoring((1_240, 1_240), (1_282, 1_282));
    assert_eq!(done.sentence, "Backed up 2 minutes ago.");
    // NO TIME IS ESTIMATED.
    assert!(!previews.sentence.contains("minute") && !originals.sentence.contains("left"));
    // A VAULT THAT IS NOT RESTORING says nothing of it.
    let calm = line::line(
        EN,
        Some(&reading(&with_classes(all_held()))),
        false,
        false,
        NOW,
    );
    assert!(!calm.sentence.contains("Restoring"));
}

// ---- THE SETTINGS-STYLE PAGE (#1173) ----

fn title_of(status: wire::BackupStatusResponse) -> String {
    Page::open(status).card().title
}

#[test]
fn before_pairing_the_page_is_one_card_and_the_setup_row() {
    let unpaired = Page::open(status(Vec::new())).data();
    let card = unpaired.card.expect("a card");
    assert_eq!(card.title, "Not backed up yet");
    assert_eq!(
        card.sentence,
        "This phone holds the only copy of your vault."
    );
    assert_eq!(card.action_label, "Pair a backup device");
    assert!(unpaired.add_destination.is_some());
    let setup = unpaired.setup.expect("the setup row");
    assert_eq!(setup.title, "Set up your computer");
    assert_eq!(setup.open, Some(routes::setup_guide(false)));
    assert!(unpaired.options.is_none() && unpaired.key_heading.is_empty());
    assert!(unpaired.restore_label.is_empty());
    // A paired vault, and a vault that moved, draw no setup row.
    assert!(Page::open(paired()).data().setup.is_none());
    assert!(
        Page::open(wire::BackupStatusResponse {
            frozen: true,
            ..paired()
        })
        .data()
        .setup
        .is_none()
    );
}

#[test]
fn the_card_names_where_the_backup_stands_in_one_title() {
    assert_eq!(title_of(paired()), "Backed up");
    assert_eq!(title_of(status(Vec::new())), "Not backed up yet");
    assert_eq!(
        title_of(wire::BackupStatusResponse {
            frozen: true,
            ..paired()
        }),
        "Moved to another phone"
    );
    let mut running = Page::open(paired());
    running.say(wire::backup_home_event::Kind::BackUpNow(
        wire::backup_home_event::BackUpNow {},
    ));
    assert_eq!(running.card().title, "Connecting to Home laptop");
    running.answered();
    assert_eq!(running.card().title, "Backing up");
    // Unreached is the line's own predicate: exactly STALE_MS ago still answers.
    let seen = |at: i64| {
        let mut unreached = paired();
        unreached.destinations[0].last_seen_ms = at;
        title_of(unreached)
    };
    assert_eq!(seen(NOW - STALE_MS), "Backed up");
    assert_eq!(seen(NOW - STALE_MS - 1), "Can’t reach Home laptop");
    assert_eq!(seen(0), "Can’t reach Home laptop");
}

/// New edits win over a device problem, and nothing is claimed beyond what was acknowledged.
#[test]
fn new_edits_waiting_win_over_a_device_that_is_full() {
    let mut full = paired();
    full.pending_writes = 2;
    full.destinations[0].reach = wire::WaitReason::Refused as i32;
    let card = Page::open(full).card();
    assert_eq!(card.title, "Not fully backed up");
    assert!(
        card.sentence.starts_with("Home laptop is full. "),
        "{}",
        card.sentence
    );
    assert_eq!(card.action(), wire::BackupCardAction::BackUpNow);
}

#[test]
fn a_device_row_says_when_it_was_reached_in_amber_only_once_it_is_stale() {
    let row_seen = |at: i64| {
        let mut device = home_laptop();
        device.last_seen_ms = at;
        Page::open(status(vec![device])).data().destinations[0].attention
    };
    assert!(
        !row_seen(NOW - 2 * DAY),
        "two days is the boards' grey \"Reached 2 days ago\""
    );
    assert!(!row_seen(NOW - STALE_MS));
    assert!(row_seen(NOW - STALE_MS - 1));
    assert!(row_seen(0));
}

#[test]
fn a_backup_device_that_has_not_answered_says_when_it_last_did_and_what_to_check() {
    use wire::BackupClass as C;
    use wire::WaitReason as W;
    let classes = vec![
        class(C::Records, true, 0, 0, &[]),
        class(C::Thumbnails, false, 1_240, 1_056, &[(W::Gateway, 184)]),
        class(C::Originals, false, 1_282, 1_070, &[(W::Gateway, 212)]),
    ];
    let mut unreached = with_classes(classes.clone());
    unreached.destinations = vec![wire::Destination {
        classes,
        ..gateway(
            "gw-1",
            "Studio Mac mini",
            Some("192.168.1.20:7443"),
            NOW - 5 * DAY,
            NOW - 5 * DAY,
        )
    }];
    unreached.acked_at_ms = Some(NOW - 5 * DAY);
    let data = Page::open(unreached).data();
    let card = data.card.clone().expect("a card");
    assert_eq!(card.title, "Can’t reach Studio Mac mini");
    assert!(
        card.sentence.starts_with("It hasn’t answered since ")
            && card
                .sentence
                .ends_with("so check it’s awake and on this network."),
        "{}",
        card.sentence
    );
    // WHAT WAITS IS IN ITS ROW; there is no second list.
    assert_eq!(data.apps.len(), 3);
    assert_eq!(data.apps[1].note, "Waiting for Studio Mac mini");
    assert_eq!(data.apps[2].note, "Waiting for Studio Mac mini");
    let calm = Page::open(with_classes(all_held())).card();
    assert_eq!(calm.title, "Backed up");
}

#[test]
fn wi_fi_and_cellular_lists_the_three_rules_inline_with_one_picked() {
    let mut page = Page::open(paired());
    let data = page.data();
    assert_eq!(data.travel_heading, "Wi-Fi and cellular");
    assert_eq!(data.recovery_heading, "Recovery");
    assert_eq!(data.rule_choices.len(), 3);
    assert!(data.rule_choices[0].picked, "Wi-Fi only is the default");
    let names: Vec<&str> = data.rule_choices.iter().map(|c| c.label.as_str()).collect();
    assert_eq!(
        names,
        [
            "Wi-Fi only",
            "Photos on cellular too",
            "Download when tapped"
        ]
    );
    // Choosing moves the value, and what is picked is the one sentence.
    page.say(wire::backup_home_event::Kind::RuleChosen(
        wire::backup_home_event::RuleChosen {
            stored: "wifi-and-cellular-photos".into(),
        },
    ));
    let data = page.data();
    let picked: Vec<&str> = data
        .rule_choices
        .iter()
        .filter(|c| c.picked)
        .map(|c| c.stored.as_str())
        .collect();
    assert_eq!(picked, ["wifi-and-cellular-photos"]);
}

#[test]
fn recovery_has_a_summary_and_a_restore_row_and_a_moved_vault_has_no_restore() {
    let data = Page::open(paired()).data();
    assert_eq!(data.restore_label, "Restore my vault");
    assert_eq!(data.key_summary, "Syncs if iCloud Keychain is on");
    let moved = Page::open(wire::BackupStatusResponse {
        frozen: true,
        ..paired()
    })
    .data();
    assert_eq!(moved.restore_label, "");
}

/// **#1301, board BackupUnsettled.** A restore stopped after its claim: the phone waits to hear
/// whose the vault is, and never says that another phone took it.
#[test]
fn an_unsettled_vault_waits_for_its_backup_device_and_names_no_other_phone() {
    let waits = |pending_writes| wire::BackupStatusResponse {
        destinations: vec![wire::Destination {
            reach_state: wire::DestinationReach::Unsettled as i32,
            reach: wire::WaitReason::Gateway as i32,
            ..home_laptop()
        }],
        pending_writes,
        ..paired()
    };
    for pending_writes in [0, 3] {
        let mut page = Page::open(waits(pending_writes));
        let card = page.data().card.expect("a card");
        assert_eq!(card.title, "Waiting for Home laptop");
        assert_eq!(
            card.sentence,
            "A restore didn’t finish, so this phone is read-only until it answers."
        );
        assert_eq!(card.action(), wire::BackupCardAction::BackUpNow);
        let line = lined(&waits(pending_writes), false);
        assert_eq!(line.sentence, "Waiting for Home laptop");
        assert_eq!(line.detail, "Read-only here.");
        assert_eq!(line.tone(), wire::backup_line::Tone::Attention);
        page.say(wire::backup_home_event::Kind::BackUpNow(
            wire::backup_home_event::BackUpNow {},
        ));
        assert_eq!(
            page.service_takes_the_ask(),
            [wire::pass_asked::Ask::BackUpNow],
            "the button asks it again"
        );
    }
    let old = wire::BackupStatusResponse {
        destinations: vec![wire::Destination {
            reach_state: wire::DestinationReach::GatewayOld as i32,
            ..home_laptop()
        }],
        ..paired()
    };
    assert_eq!(Page::open(old).card().title, "Home laptop needs an update");
}

/// **#1301, boards BackupMovedOn and BackupUsePhone.** A moved vault offers "Use this phone
/// instead"; it asks first, Cancel changes nothing, and Continue opens the ordinary restore.
#[test]
fn a_moved_vault_offers_to_use_this_phone_and_continue_is_the_ordinary_restore() {
    let moved = || wire::BackupStatusResponse {
        frozen: true,
        ..paired()
    };
    assert_eq!(
        Page::open(paired()).card().action(),
        wire::BackupCardAction::None
    );

    let say = |page: &mut Page, kind| page.say(kind);
    let mut page = Page::open(moved());
    let data = page.data();
    assert_eq!(
        data.card.as_ref().expect("a card").action_label,
        "Use this phone instead"
    );
    assert!(
        data.use_phone.is_none(),
        "nothing is asked until it is pressed"
    );

    say(
        &mut page,
        wire::backup_home_event::Kind::UsePhonePressed(wire::backup_home_event::UsePhonePressed {}),
    );
    let ask = page.data().use_phone.expect("it asks first");
    assert_eq!(ask.title, "Use this phone instead?");
    assert!(
        ask.body.ends_with("Your other phone becomes read-only."),
        "{}",
        ask.body
    );
    assert_eq!(ask.confirm_label, "Continue");
    assert!(page.posts.is_empty());

    say(
        &mut page,
        wire::backup_home_event::Kind::UsePhoneCancelled(
            wire::backup_home_event::UsePhoneCancelled {},
        ),
    );
    assert!(page.data().use_phone.is_none() && page.posts.is_empty());

    say(
        &mut page,
        wire::backup_home_event::Kind::UsePhoneConfirmed(
            wire::backup_home_event::UsePhoneConfirmed {},
        ),
    );
    assert!(
        page.posts.is_empty(),
        "a confirm nobody asked for does nothing"
    );

    say(
        &mut page,
        wire::backup_home_event::Kind::UsePhonePressed(wire::backup_home_event::UsePhonePressed {}),
    );
    say(
        &mut page,
        wire::backup_home_event::Kind::UsePhoneConfirmed(
            wire::backup_home_event::UsePhoneConfirmed {},
        ),
    );
    assert!(
        page.posts.iter().any(|(screen, event)| screen == crate::shell::HOME
            && matches!(
                &event.kind,
                Some(E::Home(home)) if matches!(home.kind, Some(wire::home_event::Kind::Restore(_)))
            )),
        "{:?}",
        page.posts
    );
    assert!(page.data().use_phone.is_none());

    let mut live = Page::open(paired());
    live.say(wire::backup_home_event::Kind::UsePhonePressed(
        wire::backup_home_event::UsePhonePressed {},
    ));
    assert!(
        live.data().use_phone.is_none(),
        "a vault still here never asks"
    );
}

// ---------------------------------------------------------------------------
// Check my backup (#1188, B6): the page says what the core found, in the approved words.
// ---------------------------------------------------------------------------

mod check_my_backup {
    use wire::device_check::{NotRun, Verdict};

    use super::*;

    /// Tuesday 10 November 2026, 21:40 UTC.
    const TUESDAY: i64 = 1_794_346_800_000;
    /// Sunday 8 November 2026, 21:40 UTC.
    const SUNDAY: i64 = TUESDAY - 2 * 86_400_000;

    fn device(label: &str, verdict: Verdict) -> wire::DeviceCheck {
        wire::DeviceCheck {
            gateway_id: format!("id-{label}"),
            label: label.to_owned(),
            verdict: verdict as i32,
            snapshot_ms: TUESDAY,
            ..Default::default()
        }
    }

    fn drawn(page: &Check) -> wire::BackupCheckState {
        let shell = Page::over(steady());
        let ctx = Ctx::new(&shell.fake, &shell.env);
        page.drawn(&ctx)
    }

    #[test]
    fn a_backup_that_opens_says_when_and_how_much_was_read() {
        let mut opens = device("Mac mini", Verdict::Opens);
        opens.files_held = 91_204;
        opens.files_opened = 40;
        let state = drawn(&Check::resting(true, Some((vec![opens], Check::now_ms()))));
        assert_eq!(
            state.rows[0].line,
            "Your backup from 10 Nov 2026, 21:40 opens."
        );
        assert_eq!(
            state.rows[0].detail,
            "91,204 files are there. 40 were read."
        );
        assert_eq!(state.rows[0].tone, wire::BackupCheckTone::Ok as i32);
        assert_eq!(state.heading, "Checked just now");
        assert_eq!(state.action, wire::BackupCheckAction::Check as i32);
        assert_eq!(state.action_label, "Check again");
        assert!(state.back_up_now_label.is_empty(), "nothing to send again");
    }

    #[test]
    fn everything_was_read_is_said_only_when_every_file_was() {
        let line = |held: u64, opened: u64, sampled: u64, excludes: bool| {
            let mut opens = device("Mac mini", Verdict::Opens);
            opens.files_held = held;
            opens.files_opened = opened;
            opens.files_sampled = sampled;
            let page = Check::resting(true, Some((vec![opens], Check::now_ms())))
                .leaving_videos_out(excludes);
            let state = drawn(&page);
            (state.rows[0].line.clone(), state.left_out)
        };
        let whole = "Your backup from 10 Nov 2026, 21:40 opens. Everything in it was read.";
        assert_eq!(line(12, 12, 0, false).0, whole);
        assert_eq!(line(0, 0, 0, false).0, whole, "a vault with no files");
        for (held, opened, sampled) in [(12, 11, 0), (12, 11, 1)] {
            assert!(!line(held, opened, sampled, false).0.contains("Everything"));
        }
        let (said, left_out) = line(12, 12, 0, true);
        assert!(!said.contains("Everything"));
        assert_eq!(left_out, "Videos weren’t checked.");
    }

    #[test]
    fn a_failure_is_a_failure_and_offers_a_pass() {
        let mut wont = device("Office Mac", Verdict::WontOpen);
        wont.older_snapshot_ms = SUNDAY;
        let mut missing = device("Garage drive", Verdict::MissingFiles);
        missing.files_missing = 3;
        let damaged = device("Parents' Mac", Verdict::DamagedFile);
        let state = drawn(&Check::resting(
            true,
            Some((vec![wont, missing, damaged], NOW)),
        ));
        let lines: Vec<&str> = state.rows.iter().map(|r| r.line.as_str()).collect();
        assert_eq!(
            lines,
            [
                "The newest backup is damaged.",
                "Your backup from 10 Nov 2026, 21:40 is missing 3 files.",
                "Your backup from 10 Nov 2026, 21:40 has a damaged file.",
            ]
        );
        assert_eq!(
            state.rows[0].detail,
            "The one from 8 Nov 2026, 21:40 is fine."
        );
        assert!(
            state
                .rows
                .iter()
                .all(|r| r.tone == wire::BackupCheckTone::Bad as i32)
        );
        assert_eq!(state.back_up_now_label, "Back up now");
    }

    #[test]
    fn a_device_that_was_not_checked_is_never_drawn_as_a_pass() {
        let reasons = [
            (NotRun::NotPaired, "It isn’t paired with this phone."),
            (NotRun::DidNotAnswer, "It didn’t answer."),
            (NotRun::WaitingForWifi, "Checking needs Wi-Fi."),
            (
                NotRun::TooOld,
                "It needs an update. Update Centraid on Device, then check again.",
            ),
            (
                NotRun::PairAgain,
                "It doesn’t recognize this phone. Pair it again.",
            ),
            (NotRun::Moved, "Another phone took over this backup."),
            (NotRun::NeedsSpace, "This phone needs more free space."),
            (NotRun::Stopped, "It was stopped before it finished."),
        ];
        let devices: Vec<wire::DeviceCheck> = reasons
            .iter()
            .map(|(why, _)| {
                let mut d = device("Device", Verdict::NotRun);
                d.not_run = *why as i32;
                d
            })
            .collect();
        let state = drawn(&Check::resting(true, Some((devices, Check::now_ms()))));
        for (row, (_, said)) in state.rows.iter().zip(reasons) {
            assert_eq!(row.line, said);
            assert!(row.detail.is_empty());
            assert_eq!(row.tone, wire::BackupCheckTone::NotRun as i32);
        }
        assert_eq!(state.heading, "Not checked");
        assert!(state.back_up_now_label.is_empty());
    }

    #[test]
    fn a_running_check_draws_a_determinate_bar_and_names_the_device() {
        let state = drawn(&Check::running(wire::CheckProgress {
            running: true,
            gateway_id: "id".to_owned(),
            label: "Office Mac".to_owned(),
            done: 112,
            total: 260,
        }));
        assert!(state.running);
        assert!((state.fraction - 112.0 / 260.0).abs() < 1e-6);
        assert_eq!(state.rows[0].detail, "43%");
        assert_eq!(state.action, wire::BackupCheckAction::Stop as i32);
        assert_eq!(state.heading, "Checking");
    }

    #[test]
    fn nothing_paired_offers_no_check() {
        let state = drawn(&Check::resting(false, None));
        assert_eq!(state.action, wire::BackupCheckAction::None as i32);
        assert_eq!(state.standing, "No backup device is paired.");
        assert_eq!(
            state.intro,
            "Opens your backup in a spare copy and reads files from it. Your vault isn’t touched."
        );
    }
}

// ---------------------------------------------------------------------------
// One backup device behind, full, or holding an older backup (#1188, NB1, B4): the card names
// it by the name the member gave it, and "backed up" is never said while a device owes anything.
// ---------------------------------------------------------------------------

mod one_device_behind {
    use super::*;

    fn office(change: impl FnOnce(&mut wire::Destination)) -> wire::BackupStatusResponse {
        let mut behind = gateway(
            "gw-2",
            "Office Mac",
            Some("192.168.1.30:7443"),
            NOW - 2 * 86_400_000,
            NOW - 2 * 86_400_000,
        );
        behind.held_bytes = 4_700 * MB;
        change(&mut behind);
        wire::BackupStatusResponse {
            destinations: vec![behind],
            ..status(Vec::new())
        }
    }

    #[test]
    fn every_device_current_says_backed_up() {
        let page = Page::open(office(|_| {}));
        assert_eq!(page.line().status, "Backed up 2 minutes ago");
        assert_eq!(page.card().title, "Backed up");
    }

    /// **"UP TO DATE" IS SAID ONLY OF A DEVICE NOTHING WAITS FOR** (#1188, NB1): items waiting for
    /// any reason leave every device that lacks something with its count behind, state first, and
    /// no row reads "Up to date" while it does.
    #[test]
    fn items_waiting_never_yield_up_to_date_on_a_row_that_waits() {
        for lagging in [212_u64, 0] {
            let mut status = office(|d| {
                d.behind_files = lagging;
                d.records_behind = lagging == 0;
            });
            status.photos_total = 1_240;
            status.photos_held = 1_240 - lagging;
            status.waiting = waiting(&[(wire::WaitReason::Wifi, 212)]);
            let standing =
                crate::backup::states::standing_words(EN, &reading(&status).destinations[0]);
            let data = Page::open(status).data();
            let behind = &format!("{} \u{b7} {standing}", row_line(&data.destinations[0]));
            assert!(!behind.ends_with("Up to date"), "{behind}");
            if lagging > 0 {
                assert!(
                    behind.starts_with("Holds") && behind.ends_with("1,028 of 1,240 photos"),
                    "{behind}"
                );
            } else {
                assert!(behind.ends_with("Records waiting"), "{behind}");
            }
        }
    }

    /// THE CARD'S GLYPH (BackupBehind, BackupBehindFull, BackupBacklog): a clock where the backup
    /// only waits, an alert where the device's operator has to act.
    #[test]
    fn the_status_badge_is_a_clock_while_waiting_and_an_alert_when_someone_must_act() {
        let behind = Page::open(office(|d| {
            d.behind_files = 184;
            d.reach = wire::WaitReason::Gateway as i32;
        }))
        .data();
        assert_eq!(behind.card.expect("a card").title, "Can’t reach Office Mac");
        let full = Page::open(wire::BackupStatusResponse {
            photos_total: 1_240,
            photos_held: 1_056,
            ..office(|d| {
                d.behind_files = 184;
                d.reach = wire::WaitReason::Refused as i32;
            })
        })
        .data();
        assert_eq!(
            full.card.as_ref().expect("a card").title,
            "Office Mac is full"
        );
        let row = &full.destinations[0];
        assert_eq!(row.held, "Holds 4.7 GB \u{b7} 1,056 of 1,240 photos");
        assert!(row.standing_warns);
        let pair_again = Page::open(office(|d| d.pair_again = true)).card();
        assert_eq!(pair_again.mark, "AlertCircle");
    }

    /// ONE TRUTH ON A ROW: a device that never acknowledged a backup says it is catching up, beside
    /// "Not backed up yet", and is never "Up to date" in the same breath.
    #[test]
    fn a_device_that_never_acknowledged_a_backup_is_not_up_to_date() {
        let status = office(|d| d.last_ack_ms = 0);
        assert_eq!(
            crate::backup::states::standing_words(EN, &reading(&status).destinations[0]),
            "Catching up"
        );
        let data = Page::open(status).data();
        assert_eq!(data.destinations[0].backed_up, "Not backed up yet");
    }

    #[test]
    fn a_silent_device_is_named_with_the_day_it_last_answered() {
        let mut silent = office(|d| {
            d.behind_files = 184;
            d.reach = wire::WaitReason::Gateway as i32;
        });
        let mut behind = all_held();
        behind[1] = class(wire::BackupClass::Thumbnails, false, 1_240, 1_056, &[]);
        silent.destinations[0].classes = behind.clone();
        behind[1].waiting = waiting(&[(wire::WaitReason::Gateway, 184)]);
        silent.classes = behind;
        let page = Page::open(silent);
        let line = page.line();
        assert_eq!(line.status, "Can’t reach Office Mac");
        assert_eq!(line.sentence, "Can’t reach Office Mac");
        assert_eq!(line.tone, Tone::Attention as i32);
        let card = page.card();
        assert_eq!(card.title, "Can’t reach Office Mac");
        assert!(
            card.sentence.starts_with("It hasn’t answered since "),
            "{}",
            card.sentence
        );
        let data = page.data();
        assert!(!data.destinations[0].standing_warns);
        assert_eq!(data.apps[1].note, "Waiting for Office Mac");
        assert_eq!(data.apps[1].status, "Waiting");
    }

    /// **EACH REFUSAL IS WORDED FOR ITS OWN REMEDY** (#1188, item 21): a full disk says to free
    /// space on the device, a file over its limit says to update, and a code
    /// this build does not know says the device is refusing. None says "full" for the others.
    #[test]
    fn a_refusal_is_worded_for_its_own_remedy() {
        let too_large = Page::open(office(|d| {
            d.behind_files = 3;
            d.reach = wire::WaitReason::TooLarge as i32;
        }));
        assert_eq!(
            too_large.line().status,
            "A file is too large for Office Mac"
        );
        let card = too_large.card();
        assert_eq!(card.title, "A file is too large for Office Mac");
        assert_eq!(
            card.sentence,
            "Update Centraid on this phone and on Office Mac, then back up again."
        );

        let other = Page::open(office(|d| {
            d.behind_files = 3;
            d.reach = wire::WaitReason::RefusedOther as i32;
        }));
        assert_eq!(other.line().status, "Office Mac isn’t accepting the backup");
        let card = other.card();
        assert_eq!(card.title, "Office Mac isn’t accepting the backup");
        assert!(!card.sentence.contains("full"), "{}", card.sentence);
    }

    #[test]
    fn a_full_device_says_so_in_its_card_and_its_row() {
        let page = Page::open(office(|d| {
            d.behind_files = 184;
            d.reach = wire::WaitReason::Refused as i32;
        }));
        assert_eq!(page.line().status, "Office Mac is full");
        assert_eq!(
            page.card().sentence,
            "Free some space on it, then back up again."
        );
    }

    #[test]
    fn what_stops_the_backup_is_named_first_while_new_edits_wait() {
        for (reach, reason) in [
            (wire::WaitReason::Gateway, "Can’t reach Office Mac. It "),
            (wire::WaitReason::Refused, "Office Mac is full. Free "),
            (
                wire::WaitReason::TooLarge,
                "A file is too large for Office Mac. Update ",
            ),
        ] {
            let mut status = office(|d| d.reach = reach as i32);
            status.pending_writes = 2;
            let page = Page::open(status);
            let card = page.card();
            assert_eq!(card.title, "Not fully backed up");
            assert!(card.sentence.starts_with(reason), "{}", card.sentence);
            let home = page.line().status;
            assert!(
                reason.starts_with(home.split_inclusive(". ").next().unwrap_or_default()),
                "{home}"
            );
            assert!(home.ends_with("New edits are not backed up"), "{home}");
        }
    }

    #[test]
    fn a_run_shows_a_bar_only_while_something_moves() {
        use crate::backup::card::{Run, status};
        let run = |run: Run, change: fn(&mut wire::BackupStatusResponse)| {
            let mut told = office(|_| {});
            change(&mut told);
            status(EN, "UTC", &reading(&told), false, run, NOW)
        };
        let asking = run(Run::Connecting, |_| {});
        assert_eq!(asking.title, "Connecting to Office Mac");
        assert!(asking.running && !asking.progress_known);
        let repairing = run(Run::Connecting, |s| {
            s.acked_at_ms = None;
            s.destinations[0].newest_damaged = true;
        });
        assert_eq!(repairing.sentence, "Newest backup is damaged");
        let edits = run(Run::Going, |s| {
            s.total_bytes = 10;
            s.confirmed_bytes = 10;
        });
        assert_eq!(edits.title, "Backing up");
        assert!(edits.running && !edits.progress_known);
        let files = run(Run::Going, |s| {
            s.total_bytes = 10;
            s.confirmed_bytes = 5;
            s.pending_bytes = 5;
        });
        assert!(files.progress_known);
        let full = run(Run::Going, |s| {
            s.destinations[0].reach = wire::WaitReason::Refused as i32
        });
        assert_eq!(full.title, "Office Mac is full");
        assert!(!full.running);
    }

    #[test]
    fn a_rollback_that_took_the_acknowledgements_still_names_the_device() {
        let mut status = office(|d| d.rolled_back = true);
        status.acked_at_ms = None;
        let line = Page::open(status).line();
        assert_eq!(line.status, "Office Mac has an older backup");
        assert_eq!(line.sentence, line.status);
    }

    #[test]
    fn a_device_holding_an_older_backup_is_a_plain_warning() {
        let page = Page::open(office(|d| d.rolled_back = true));
        assert_eq!(page.line().status, "Office Mac has an older backup");
        let card = page.card();
        assert_eq!(card.title, "Not fully backed up");
        assert_eq!(
            card.sentence,
            "Office Mac holds an older copy than this phone sent."
        );
        for class in &page.data().apps {
            assert_eq!(class.status, "Not confirmed", "{}", class.app_id);
        }
    }
}

// ---------------------------------------------------------------------------
// The one-time recovery-key prompt after the first confirmed backup (#1188, NB5).
// ---------------------------------------------------------------------------

mod recovery_key_prompt {
    use super::*;

    fn key_only_here(status: wire::BackupStatusResponse) -> Page {
        let mut page = Page::over(status);
        page.shell.synced.clear();
        page.send(E::Appeared(wire::Appeared {}));
        page.serve();
        page
    }

    #[test]
    fn it_is_asked_once_after_the_first_confirmed_backup_and_never_again() {
        let mut page = key_only_here(steady());
        let prompt = page.data().key_prompt.expect("the prompt is due");
        assert_eq!(prompt.title, "Save your recovery key");
        assert_eq!(
            prompt.body,
            "Without it, your backup can’t be opened on a new phone."
        );
        assert_eq!(
            (prompt.save_label.as_str(), prompt.not_now_label.as_str()),
            ("Save recovery key", "Not now")
        );
        assert_eq!(prompt.save, Some(routes::show_key()));
        assert!(!prompt.body.to_lowercase().contains("words"));

        page.say(wire::backup_home_event::Kind::KeyPromptAnswered(
            wire::backup_home_event::KeyPromptAnswered {},
        ));
        page.serve();
        assert!(page.data().key_prompt.is_none());
        assert!(
            page.shell.device.contains_key(rule_key_prompt()),
            "remembered on this phone"
        );
        // A LATER OPEN READS IT BACK.
        page.send(E::Appeared(wire::Appeared {}));
        page.serve();
        assert!(page.data().key_prompt.is_none());
    }

    #[test]
    fn it_is_asked_for_a_key_that_may_sync_and_not_once_a_copy_is_saved() {
        let mut page = Page::open(steady());
        assert!(page.shell.synced.contains_key(secrets::SEED_KEY));
        assert!(page.data().key_prompt.is_some(), "a synced key is no copy");
        page.shell
            .device
            .insert(secrets::WORDS_SAVED.to_owned(), "1".to_owned());
        page.send(E::Appeared(wire::Appeared {}));
        page.serve();
        assert!(page.data().key_prompt.is_none());
    }

    #[test]
    fn it_waits_for_a_confirmed_backup() {
        let mut never = steady();
        never.acked_at_ms = None;
        assert!(key_only_here(never).data().key_prompt.is_none());
    }

    fn rule_key_prompt() -> &'static str {
        super::super::rule::KEY_PROMPT_KEY
    }
}

mod stale_notice_offered {
    use super::*;
    use crate::backup::alerts;
    use crate::kit::permission::Channel;

    fn stale_by(days: i64) -> wire::BackupStatusResponse {
        let at = NOW - days * DAY;
        wire::BackupStatusResponse {
            destinations: vec![gateway(
                "gw-1",
                "Home laptop",
                Some("192.168.1.20:7443"),
                NOW,
                at,
            )],
            acked_at_ms: Some(at),
            last_snapshot_ms: Some(at),
            content_total: 10,
            content_confirmed: 10,
            ..Default::default()
        }
    }

    /// **A PAIRED DEVICE TWO DAYS STALE, BACKUP NEVER OPENED**: a fresh start of the service alone
    /// ends with the first warning offered to the notification service, scheduled for three days
    /// after the last confirmed backup. No Backup screen is built anywhere in this test.
    #[test]
    fn a_fresh_start_with_a_stale_device_offers_the_notice_without_backup_ever_opening() {
        let fake = Fake {
            status: RefCell::new(Some(stale_by(2))),
            reads: Cell::new(0),
            clock_ms: Cell::new(None),
        };
        let env = Environment::default();
        let mut service = alerts::build(&alerts::route()).expect("the service builds");
        let ctx = Ctx::new(&fake, &env);
        service.update(
            wire::ScreenEvent {
                kind: Some(E::Appeared(wire::Appeared {})),
            },
            &ctx,
        );
        let notices = ctx.alerts().notices();
        assert_eq!(notices.len(), 2, "{notices:?}");
        assert!(
            notices
                .iter()
                .all(|notice| notice.channel == Channel::Backup)
        );
        assert!(
            notices[0].id.starts_with("backup-stale:"),
            "{}",
            notices[0].id
        );
        assert_eq!(notices[0].fire_at_ms, NOW - 2 * DAY + 3 * DAY);
        assert_eq!(notices[0].opens, routes::home());
        assert_eq!(ctx.alerts().wanted().len(), 2);
    }

    /// **A READ THAT FAILED IS NOT AN EMPTY LEDGER**: the offer stands; a new confirmed backup replaces
    /// its ids.
    #[test]
    fn a_failed_read_keeps_the_offer_and_a_new_backup_replaces_its_ids() {
        let fake = Fake {
            status: RefCell::new(Some(stale_by(2))),
            reads: Cell::new(0),
            clock_ms: Cell::new(None),
        };
        let env = Environment::default();
        let mut service = alerts::build(&alerts::route()).expect("the service builds");
        let ctx = Ctx::new(&fake, &env);
        let appear = || wire::ScreenEvent {
            kind: Some(E::Appeared(wire::Appeared {})),
        };
        service.update(appear(), &ctx);
        assert_eq!(ctx.alerts().notices().len(), 2);
        let before: Vec<String> = ctx.alerts().notices().into_iter().map(|n| n.id).collect();

        *fake.status.borrow_mut() = None;
        service.update(appear(), &ctx);
        assert_eq!(
            ctx.alerts().notices().len(),
            2,
            "a failed read changes nothing"
        );

        *fake.status.borrow_mut() = Some(status(vec![home_laptop()]));
        service.update(appear(), &ctx);
        // THE NEW BACKUP REPLACES THE OLD IDS (deterministic from the last confirmed backup): the
        // notices stay scheduled ahead from the fresh one, and none of the old are wanted.
        let after = ctx.alerts().notices();
        assert_eq!(after[0].fire_at_ms, NOW + 3 * DAY, "{after:?}");
        assert!(
            after.iter().all(|notice| !before.contains(&notice.id)),
            "{after:?} against {before:?}"
        );
        assert!(ctx.alerts().wanted().iter().all(|id| !before.contains(id)));
    }
}

mod notification_ask {
    use super::*;
    use crate::kit::permission::AlertFacts;

    fn opened(permission: Option<wire::NotificationPermission>) -> Page {
        let mut page = Page::over(status(vec![home_laptop()]));
        page.alerts.set(AlertFacts {
            permission,
            ..AlertFacts::default()
        });
        page.send(E::Appeared(wire::Appeared {}));
        page.serve();
        page
    }

    fn just_paired(page: &mut Page) {
        page.say(wire::backup_home_event::Kind::Paired(
            wire::backup_home_event::Paired {
                label: "Home laptop".to_owned(),
                from_settings: false,
            },
        ));
        page.serve();
    }

    #[test]
    fn a_pairing_is_said_over_backup_and_the_question_comes_once_right_then() {
        let mut page = opened(Some(wire::NotificationPermission::Granted));
        assert_eq!(said(&page.data()), "");
        just_paired(&mut page);
        let data = page.data();
        assert_eq!(said(&data), "Paired with Home laptop");
        assert_eq!(
            data.status.expect("a message").kind(),
            wire::StatusKind::Done
        );
        assert!(data.notify_ask.is_none(), "the phone was asked before");

        let mut page = opened(Some(wire::NotificationPermission::NotAsked));
        assert!(
            page.data().notify_ask.is_none(),
            "a device paired some other day asks nothing"
        );
        just_paired(&mut page);
        let data = page.data();
        assert!(data.notify_ask.is_some());
        assert_eq!(said(&data), "", "one thing at a time");
        page.say(wire::backup_home_event::Kind::NotifyAllow(
            wire::backup_home_event::NotifyAllow {},
        ));
        page.serve();
        let data = page.data();
        assert!(data.notify_ask.is_none());
        assert_eq!(said(&data), "Paired with Home laptop");
        just_paired(&mut page);
        assert!(page.data().notify_ask.is_none(), "an answer is final");
    }

    #[test]
    fn what_was_done_is_not_said_again_after_a_visit_to_another_tab() {
        let mut page = opened(Some(wire::NotificationPermission::Granted));
        just_paired(&mut page);
        assert_eq!(said(&page.data()), "Paired with Home laptop");
        page.send(E::TabHidden(wire::TabHidden {}));
        assert_eq!(said(&page.data()), "");
    }

    /// **THE ASK**: a paired device and a phone never asked show the explanation; "Allow
    /// notifications" asks the one notification service (and nothing else does).
    #[test]
    fn a_paired_device_and_an_unasked_phone_show_the_ask_and_allow_calls_the_service() {
        let mut page = opened(Some(wire::NotificationPermission::NotAsked));
        just_paired(&mut page);
        let data = page.data();
        let ask = data.notify_ask.expect("the ask is shown");
        assert_eq!(ask.title, "Home laptop is paired");
        assert_eq!(ask.allow_label, "Allow notifications");
        assert!(data.notify_off.is_empty(), "the ask is the thing on screen");
        assert!(!page.alerts.take_ask(), "showing the ask asks nothing");
        page.say(wire::backup_home_event::Kind::NotifyAllow(
            wire::backup_home_event::NotifyAllow {},
        ));
        assert!(
            page.alerts.take_ask(),
            "Allow notifications asks the service"
        );
    }

    /// **ONE SHEET AT A TIME**: while the notification ask is up the recovery key's prompt waits,
    /// and it comes once that ask is answered.
    #[test]
    fn the_recovery_key_prompt_waits_for_the_notification_ask() {
        let mut page = Page::over(steady());
        page.shell.synced.clear();
        page.alerts.set(AlertFacts {
            permission: Some(wire::NotificationPermission::NotAsked),
            ..AlertFacts::default()
        });
        page.send(E::Appeared(wire::Appeared {}));
        page.serve();
        just_paired(&mut page);
        let data = page.data();
        assert!(data.notify_ask.is_some() && data.key_prompt.is_none());
        page.say(wire::backup_home_event::Kind::NotifyNotNow(
            wire::backup_home_event::NotifyNotNow {},
        ));
        page.serve();
        let data = page.data();
        assert!(data.notify_ask.is_none() && data.key_prompt.is_some());
    }

    /// **NOT NOW IS KEPT**: the ask goes, nothing asks the system, and it stays gone on a reopen.
    #[test]
    fn not_now_removes_the_ask_for_good_and_asks_nothing() {
        let mut page = opened(Some(wire::NotificationPermission::NotAsked));
        just_paired(&mut page);
        page.say(wire::backup_home_event::Kind::NotifyNotNow(
            wire::backup_home_event::NotifyNotNow {},
        ));
        page.serve();
        assert!(page.data().notify_ask.is_none());
        assert!(!page.alerts.take_ask());
        page.send(E::Appeared(wire::Appeared {}));
        page.serve();
        just_paired(&mut page);
        assert!(
            page.data().notify_ask.is_none(),
            "still gone after a reopen"
        );
    }

    /// **A REFUSAL IS SAID, IN THE BACKUP CHANNEL'S WORDS, WITH THE WAY TO MEND IT.**
    #[test]
    fn a_refused_grant_says_so_and_offers_settings() {
        let mut page = opened(Some(wire::NotificationPermission::Denied));
        let data = page.data();
        assert!(data.notify_ask.is_none());
        assert_eq!(data.notify_off, "Notifications are off.");
        assert_eq!(data.notify_settings_label, "Open Settings");
        page.effects.clear();
        page.say(wire::backup_home_event::Kind::NotifyOpenSettings(
            wire::backup_home_event::NotifyOpenSettings {},
        ));
        assert!(page.effects.iter().any(|effect| matches!(
            effect.kind,
            Some(wire::effect::Kind::CameraRoll(ref roll))
                if roll.action == wire::camera_roll::Action::OpenSettings as i32
        )));
    }

    /// A granted phone with the backup channel switched off says which channel; nothing is said
    /// of a phone that will deliver on time, and nothing before a device is paired.
    #[test]
    fn an_off_channel_is_named_and_a_healthy_phone_or_no_device_says_nothing() {
        let mut page = Page::over(status(vec![home_laptop()]));
        page.alerts.set(AlertFacts {
            permission: Some(wire::NotificationPermission::Granted),
            backup_channel_off: true,
            backup_channel: "Backup warnings".to_owned(),
            ..AlertFacts::default()
        });
        page.send(E::Appeared(wire::Appeared {}));
        page.serve();
        let data = page.data();
        assert!(
            data.notify_off.contains("Backup warnings"),
            "{}",
            data.notify_off
        );
        assert!(
            data.notify_settings_label.is_empty(),
            "Settings mends a refusal, not a channel"
        );

        let healthy = opened(Some(wire::NotificationPermission::Granted)).data();
        assert!(healthy.notify_ask.is_none() && healthy.notify_off.is_empty());

        let mut unpaired = Page::over(status(Vec::new()));
        unpaired.alerts.set(AlertFacts {
            permission: Some(wire::NotificationPermission::NotAsked),
            ..AlertFacts::default()
        });
        unpaired.send(E::Appeared(wire::Appeared {}));
        unpaired.serve();
        assert!(unpaired.data().notify_ask.is_none(), "no device, no ask");
    }
}

// ============================================================================
// What a member reads about backup (#1188, K1): the card is never green over a warning, a
// backlog that stood warns, a frozen phone gets no notice, "Backing up" is said only while a
// pass runs, every device says what it last backed up, and the check keeps its verdict.
// ============================================================================

mod what_a_member_reads {

    use super::*;
    use crate::backup::{alerts, reading, stale};

    /// A reading, one device, in a state a test bends.
    fn one(change: impl FnOnce(&mut wire::BackupStatusResponse)) -> wire::BackupStatusResponse {
        let mut reading = steady();
        reading.content_total = 10;
        reading.content_confirmed = 10;
        change(&mut reading);
        reading
    }

    /// Every state the line warns of, each bending one fact of a calm reading.
    fn warnings() -> Vec<(&'static str, wire::BackupStatusResponse)> {
        vec![
            ("never acknowledged", one(|r| r.acked_at_ms = None)),
            ("pair again", one(|r| r.destinations[0].pair_again = true)),
            (
                "one behind",
                one(|r| {
                    r.destinations[0].behind_files = 4;
                }),
            ),
            (
                "records behind",
                one(|r| r.destinations[0].records_behind = true),
            ),
            ("rolled back", one(|r| r.destinations[0].rolled_back = true)),
            (
                "refused",
                one(|r| r.destinations[0].reach = wire::WaitReason::Refused as i32),
            ),
            (
                "wrong device",
                one(|r| {
                    r.content_confirmed = 8;
                    r.waiting = waiting(&[(wire::WaitReason::Untrusted, 2)]);
                }),
            ),
            (
                "old acknowledgement",
                one(|r| r.acked_at_ms = Some(NOW - STALE_MS - 1)),
            ),
        ]
    }

    #[test]
    fn the_card_is_never_green_beside_a_warning_line() {
        for (name, reading) in warnings() {
            let page = Page::open(reading);
            assert_ne!(
                page.card().title,
                "Backed up",
                "{name}: green over a warning"
            );
            assert_eq!(
                page.line().tone(),
                Tone::Attention,
                "{name}: the line warns"
            );
        }
        // AND THE OTHER WAY: whenever the card is green the line is quiet.
        for status in [steady(), paired(), one(|r| r.content_confirmed = 6)] {
            let page = Page::open(status);
            if page.card().title == "Backed up" {
                assert_eq!(page.line().tone(), Tone::Quiet);
            }
        }
    }

    #[test]
    fn a_device_that_forgot_the_phone_is_attention_and_items_waiting_alone_are_quiet() {
        let forgot = Page::open(one(|r| r.destinations[0].pair_again = true)).card();
        assert_eq!(forgot.tone(), wire::BackupMarkTone::Attention);
        let waiting_a_little = one(|r| {
            r.content_confirmed = 7;
            r.waiting = waiting(&[(wire::WaitReason::Wifi, 3)]);
        });
        let page = Page::open(waiting_a_little);
        let card = page.card();
        assert_eq!(card.title, "Waiting for Wi-Fi");
        assert_eq!(card.tone(), wire::BackupMarkTone::Quiet);
        assert_eq!(page.line().tone(), Tone::Attention);
    }

    #[test]
    fn a_backlog_older_than_the_stale_threshold_warns_with_the_count_and_the_reason() {
        let mut waiting_long = reading(&one(|r| {
            r.content_confirmed = 7;
            r.photos_total = 10;
            r.photos_held = 7;
            r.waiting = waiting(&[(wire::WaitReason::Wifi, 3)]);
        }));
        // ON THE THRESHOLD IS NOT PAST IT; one millisecond after is.
        waiting_long.oldest_waiting_ms = Some(NOW - STALE_MS);
        let quiet = line::line(EN, Some(&waiting_long), false, false, NOW);
        assert!(!line::backlog_old(&waiting_long, NOW, false));
        assert_eq!(quiet.sentence, "Backed up 2 minutes ago.");
        waiting_long.oldest_waiting_ms = Some(NOW - STALE_MS - 1);
        let warned = line::line(EN, Some(&waiting_long), false, false, NOW);
        assert_eq!(warned.tone(), Tone::Attention);
        assert_eq!(
            warned.sentence,
            "7 of 10 photos backed up. The oldest has waited 3 days."
        );
        assert_eq!(warned.waiting[0].sentence, "Waiting for Wi-Fi.");
        // THE CARD'S SECOND LINE SAYS WHEN THE RECORDS WERE BACKED UP, not a byte count (BackupBacklog).
        assert_eq!(warned.detail, "Records backed up 2 minutes ago.");
        // Nothing waiting is never a backlog, whatever the age says.
        waiting_long.content_confirmed = 10;
        assert!(!line::backlog_old(&waiting_long, NOW, false));
    }

    #[test]
    fn the_cores_oldest_waiting_age_warns_on_the_page_but_not_while_a_pass_runs() {
        let backlog = || {
            one(|r| {
                r.content_confirmed = 7;
                r.waiting = waiting(&[(wire::WaitReason::Wifi, 3)]);
                r.oldest_waiting_ms = Some(NOW - STALE_MS - 1);
            })
        };
        let page = Page::open(backlog());
        assert_eq!(page.card().tone(), wire::BackupMarkTone::Attention);
        assert_eq!(page.line().tone(), Tone::Attention);
        let mut running = Page::open(backlog());
        running.say(wire::backup_home_event::Kind::BackUpNow(
            wire::backup_home_event::BackUpNow {},
        ));
        running.answered();
        assert_eq!(running.card().title, "Backing up");
        assert_eq!(running.line().tone(), Tone::Quiet);
        // A value of zero on the wire is no age.
        let none = Page::open(one(|r| {
            r.content_confirmed = 7;
            r.oldest_waiting_ms = Some(0);
        }))
        .card();
        assert_eq!(none.tone(), wire::BackupMarkTone::Quiet);
    }

    #[test]
    fn an_oldest_waiting_time_ahead_of_the_clock_is_not_believed_and_still_warns() {
        let mut ahead = reading(&one(|r| r.content_confirmed = 7));
        ahead.oldest_waiting_ms = Some(NOW + 10 * MINUTE);
        let line = line::line(EN, Some(&ahead), false, false, NOW);
        assert_eq!(line.tone(), Tone::Attention);
        assert_eq!(line.sentence, "Backed up 2 minutes ago.");
        ahead.oldest_waiting_ms = Some(NOW + MINUTE);
        assert_eq!(
            line::line(EN, Some(&ahead), false, false, NOW).tone(),
            Tone::Quiet,
            "within the tolerance it is only a clock a minute out"
        );
    }

    #[test]
    fn an_old_backlog_schedules_its_notice_from_the_oldest_waiting_item() {
        let mut backlog = reading(&one(|r| r.content_confirmed = 7));
        let queued = NOW - 2 * DAY;
        backlog.oldest_waiting_ms = Some(queued);
        let notices = stale::stale_backup_notices(EN, "UTC", &backlog, NOW);
        assert_eq!(notices.len(), 2);
        assert_eq!(notices[0].fire_at_ms, queued + STALE_MS);
        assert_eq!(notices[0].title, "Some files are not backed up");
        assert!(
            notices[0].body.starts_with("Items added "),
            "{}",
            notices[0].body
        );
        // A calm backlog schedules nothing of its own: the device's age still sets the notice.
        backlog.oldest_waiting_ms = None;
        let by_device = stale::stale_backup_notices(EN, "UTC", &backlog, NOW);
        assert_ne!(by_device[0].title, "Some files are not backed up");
    }

    #[test]
    fn a_frozen_phone_gets_no_stale_notice() {
        let mut moved = reading(&one(|r| {
            r.acked_at_ms = Some(NOW - 30 * DAY);
            r.destinations[0].last_ack_ms = NOW - 30 * DAY;
            r.frozen = true;
        }));
        assert!(stale::stale_backup_notices(EN, "UTC", &moved, NOW).is_empty());
        let standing = reading::Standing {
            reading: moved.clone(),
            now_ms: NOW,
        };
        let offer = alerts::offer_of(EN, "UTC", &standing);
        assert!(offer.notices.is_empty() && offer.wanted.is_empty());
        // The same phone, not moved, is told.
        moved.frozen = false;
        assert!(!stale::stale_backup_notices(EN, "UTC", &moved, NOW).is_empty());
    }

    #[test]
    fn backing_up_is_said_only_while_a_pass_runs() {
        let behind = reading(&one(|r| {
            r.content_confirmed = 7;
            r.photos_total = 10;
            r.photos_held = 7;
            r.waiting = waiting(&[(wire::WaitReason::Wifi, 3)]);
        }));
        let at_rest = line::line(EN, Some(&behind), false, false, NOW);
        assert_eq!(
            at_rest.status,
            "7 of 10 photos backed up. Waiting for Wi-Fi"
        );
        assert!(!at_rest.status.contains("Backing up"));
        let running = line::line(EN, Some(&behind), false, true, NOW);
        assert_eq!(running.status, "Backing up. 7 of 10 photos");
        // Whole is "Backed up" in either case.
        let whole = reading(&steady());
        assert_eq!(
            line::line(EN, Some(&whole), false, true, NOW).status,
            "Backed up 2 minutes ago"
        );
    }

    #[test]
    fn the_paired_device_says_when_it_has_never_acknowledged_a_backup() {
        let status = one(|r| r.destinations[0].last_ack_ms = 0);
        assert_eq!(
            crate::backup::states::standing_words(EN, &reading(&status).destinations[0]),
            "Catching up"
        );
        let data = Page::open(status).data();
        assert_eq!(data.destinations[0].backed_up, "Not backed up yet");
    }

    #[test]
    fn a_device_row_reads_what_it_holds_then_how_it_stands() {
        let data = Page::open(one(|r| {
            r.destinations[0].held_bytes = 5_100_000_000;
        }))
        .data();
        assert_eq!(data.destinations[0].held, "Holds 5.1 GB");
        assert!(!data.destinations[0].standing_warns);
        assert_eq!(
            data.destinations[0].detail,
            "192.168.1.20:7443 \u{b7} Reached 1 minute ago"
        );
    }

    #[test]
    fn the_page_says_how_backup_runs_on_each_platform_and_never_claims_always() {
        let mut ios = Page::open(steady()).data().posture;
        assert!(ios.contains("Swiping Centraid away stops uploads"), "{ios}");
        let mut android = Page::over(steady());
        android.env.platform = "android".to_owned();
        android.send(E::Appeared(wire::Appeared {}));
        android.serve();
        let android = android.data().posture;
        assert!(
            android.contains("your setting") && android.contains("force-stop"),
            "{android}"
        );
        for said in [&mut ios, &mut android.clone()] {
            let said = said.to_lowercase();
            assert!(
                !said.contains("always") && !said.contains("continuous"),
                "{said}"
            );
        }
    }

    #[test]
    fn check_my_backup_says_what_it_last_found_or_that_it_never_ran() {
        let paired = Page::open(steady()).data();
        assert_eq!(paired.check_status, "Opens a copy to prove it restores");
        assert!(!paired.check_warning);
        let checked = |at: i64, damaged: bool| {
            Page::open(one(|r| {
                r.destinations[0].checked_at_ms = at;
                r.destinations[0].newest_damaged = damaged;
            }))
            .data()
        };
        let sound = checked(NOW - 2 * DAY, false);
        assert_eq!(sound.check_status, "Checked 2 days ago");
        assert!(!sound.check_warning);
        let damaged = checked(NOW - HOUR, true);
        assert_eq!(damaged.check_status, "Found a problem 1 hour ago");
        assert!(damaged.check_warning);
    }

    #[test]
    fn a_damaged_newest_backup_is_said_everywhere_until_a_later_check_opens_it() {
        let told = |damaged: bool, more: fn(&mut wire::BackupStatusResponse)| {
            Page::open(one(|r| {
                r.destinations[0].checked_at_ms = NOW - HOUR;
                r.destinations[0].newest_damaged = damaged;
                r.classes = all_held();
                r.destinations[0].classes = all_held();
                more(r);
            }))
        };
        let mut page = told(true, |_| {});
        let card = page.card();
        assert_eq!(card.title, "Your newest backup is damaged");
        assert_eq!(
            card.sentence,
            "Your vault isn’t affected. Back up again to replace it."
        );
        assert_eq!(card.action_label, "Back up now");
        assert_eq!(card.tone(), wire::BackupMarkTone::Attention);
        assert_eq!(page.line().status, "Backup needs attention");
        assert_eq!(page.line().tone(), Tone::Attention);
        let data = page.data();
        assert!(data.destinations[0].standing_warns);
        let device = &reading(&one(|r| r.destinations[0].newest_damaged = true)).destinations[0];
        assert_eq!(
            crate::backup::states::standing_words(EN, device),
            "Newest backup is damaged"
        );
        let states: Vec<_> = data.apps.iter().map(|row| row.status.as_str()).collect();
        assert_eq!(states, ["Not confirmed"; 3]);
        // The core withdraws what the device acknowledged, so its counts say nothing is there.
        let withdrawn = told(true, |r| {
            r.acked_at_ms = None;
            r.pending_writes = 1;
            r.destinations[0].last_ack_ms = 0;
            r.destinations[0].held_bytes = 0;
            for class in r.classes.iter_mut().chain(&mut r.destinations[0].classes) {
                class.held = 0;
                class.backed_up = false;
                class.waiting = waiting(&[(wire::WaitReason::Window, class.total)]);
            }
        })
        .data();
        assert_eq!(
            withdrawn.destinations[0].backed_up,
            "Newest backup is damaged"
        );
        assert_eq!(withdrawn.apps[0].detail, "Newest backup is damaged");
        for row in &withdrawn.apps {
            assert!(row.note.is_empty(), "{row:?}");
            assert!(!row.detail.contains(" of "), "{row:?}");
        }
        page.say(wire::backup_home_event::Kind::BackUpNow(
            wire::backup_home_event::BackUpNow {},
        ));
        page.answered();
        assert_eq!(page.card().title, "Backing up", "the tap shows");

        // A device that cannot be reached is why the tap did not help.
        let silent = told(true, |r| {
            r.destinations[0].reach = wire::WaitReason::Gateway as i32;
            r.pending_writes = 1;
        });
        assert_eq!(silent.card().title, "Your newest backup is damaged");
        assert!(silent.card().sentence.starts_with("Can’t reach "));
        assert_eq!(silent.line().status, "Backup needs attention");

        let mended = told(false, |_| {});
        assert_eq!(mended.card().title, "Backed up");
        assert!(mended.line().status.starts_with("Backed up"));
    }

    mod the_check_page {
        use super::*;

        fn drawn(page: &Check) -> wire::BackupCheckState {
            let shell = Page::over(steady());
            let ctx = Ctx::new(&shell.fake, &shell.env);
            page.drawn(&ctx)
        }

        #[test]
        fn a_verdict_kept_earlier_stands_until_the_member_checks_again() {
            let last = |damaged: bool| {
                reading(&one(|r| {
                    r.destinations[0].checked_at_ms = Check::now_ms() - 2 * DAY;
                    r.destinations[0].newest_damaged = damaged;
                }))
            };
            let bad = drawn(&Check::resting(true, None).told(last(true)));
            assert_eq!(bad.heading, "Found a problem 2 days ago");
            assert_eq!(bad.rows[0].line, "The newest backup is damaged.");
            assert_eq!(bad.back_up_now_label, "Back up now");
            let state = drawn(&Check::resting(true, None).told(last(false)));
            assert_eq!(state.standing, "Checked 2 days ago");
            assert_eq!(state.action_label, "Check again");
            let never = drawn(&Check::resting(true, None));
            assert!(never.standing.is_empty() && never.rows.is_empty());
            assert_eq!(never.action_label, "Check my backup");
        }

        #[test]
        fn a_check_the_core_could_not_do_says_it_failed_with_retry() {
            let state = drawn(&Check::resting(true, None).failed());
            assert_eq!(state.standing, "The check didn’t finish.");
            assert_eq!(state.action_label, "Try again");
            assert_eq!(state.action, wire::BackupCheckAction::Check as i32);
            assert!(
                state.rows.is_empty(),
                "no row reads as a pass or as not checked"
            );
        }

        #[test]
        fn a_check_with_no_answer_fails_and_any_answer_is_told_to_the_backup_page() {
            let shell = Page::over(steady());
            let done = |called: wire::VaultCalled| wire::ScreenEvent {
                kind: Some(E::OffThreadDone(wire::OffThreadDone {
                    tag: super::super::super::check::JOB.to_owned(),
                    bytes: called.encode_to_vec(),
                })),
            };
            let answer = wire::Response {
                kind: Some(wire::response::Kind::CheckBackup(
                    wire::CheckBackupResponse::default(),
                )),
            };
            for (called, told) in [
                (wire::VaultCalled::default(), false),
                (
                    wire::VaultCalled {
                        response: answer.encode_to_vec(),
                        error: None,
                    },
                    true,
                ),
            ] {
                let ctx = Ctx::new(&shell.fake, &shell.env);
                let mut page = Check::resting(true, None);
                page.update(done(called), &ctx);
                assert_eq!(page.drawn(&ctx).action_label == "Try again", !told);
                // A pop alone sends the page beneath nothing.
                let posts = ctx.finish().posts;
                assert_eq!(
                    posts
                        .iter()
                        .any(|(screen, _)| screen == super::super::super::HOME),
                    told
                );
            }
        }

        #[test]
        fn back_up_now_shows_that_it_runs() {
            let shell = Page::over(steady());
            let ctx = Ctx::new(&shell.fake, &shell.env);
            let mut page = Check::resting(true, None).told(reading(&one(|r| {
                r.destinations[0].checked_at_ms = NOW;
                r.destinations[0].newest_damaged = true;
            })));
            page.update(
                wire::ScreenEvent {
                    kind: Some(E::BackupCheck(wire::BackupCheckEvent {
                        kind: Some(wire::backup_check_event::Kind::BackUpNow(
                            wire::backup_check_event::BackUpNow {},
                        )),
                    })),
                },
                &ctx,
            );
            let state = page.drawn(&ctx);
            assert!(state.running && state.back_up_now_label.is_empty());
            assert_eq!(state.heading, "Backing up");
            assert_eq!(state.left_out, "Sending a fresh copy, then checking it.");
        }
    }

    #[test]
    fn a_device_holding_every_file_is_backed_up_even_when_its_own_total_lags() {
        let status = one(|r| {
            r.classes = vec![wire::ClassStatus {
                class: wire::BackupClass::Originals as i32,
                total: 67,
                held: 67,
                backed_up: false,
                waiting: vec![wire::Waiting {
                    reason: wire::WaitReason::Gateway as i32,
                    count: 67,
                }],
                ..Default::default()
            }];
            r.destinations[0].classes = vec![wire::ClassStatus {
                class: wire::BackupClass::Originals as i32,
                total: 0,
                held: 67,
                backed_up: false,
                ..Default::default()
            }];
        });
        let rows = crate::backup::classes::rows(EN, &reading(&status), NOW);
        let originals = rows
            .iter()
            .find(|r| r.app_id == "originals")
            .expect("originals row");
        assert_eq!(originals.status, "Backed up");
        assert!(!originals.attention);
        assert_eq!(originals.note, "");
    }

    #[test]
    fn records_row_shows_last_backup_even_when_no_device_holds_newest_records() {
        let status = one(|r| {
            r.acked_at_ms = Some(NOW - 10 * MINUTE);
            r.destinations[0].records_behind = true;
            r.classes = vec![
                wire::ClassStatus {
                    class: wire::BackupClass::Records as i32,
                    total: 1,
                    held: 0,
                    backed_up: false,
                    ..Default::default()
                },
                wire::ClassStatus {
                    class: wire::BackupClass::Thumbnails as i32,
                    total: 10,
                    held: 10,
                    backed_up: true,
                    ..Default::default()
                },
                wire::ClassStatus {
                    class: wire::BackupClass::Originals as i32,
                    total: 10,
                    held: 10,
                    backed_up: true,
                    ..Default::default()
                },
            ];
            r.destinations[0].classes = r.classes.clone();
        });
        let rows = crate::backup::classes::rows(EN, &reading(&status), NOW);
        let records = rows
            .iter()
            .find(|r| r.app_id == "records")
            .expect("records row");
        assert_eq!(records.detail, "Last backup 10 minutes ago");
        assert_eq!(records.status, "Waiting");
    }

    #[test]
    fn line_and_status_do_not_claim_backed_up_when_records_are_not_held() {
        let r = reading(&one(|r| {
            r.content_confirmed = 7;
            r.waiting = waiting(&[(wire::WaitReason::Wifi, 3)]);
            r.classes = vec![wire::ClassStatus {
                class: wire::BackupClass::Records as i32,
                total: 1,
                held: 0,
                backed_up: false,
                ..Default::default()
            }];
        }));
        assert!(!r.records_held());
        let built = line::line(EN, Some(&r), false, false, NOW);
        assert_eq!(built.sentence, "Records backed up 2 minutes ago.");
        assert_eq!(built.status, "Records backed up 2 minutes ago");
    }

    #[test]
    fn waiting_sentences_ending_in_period_never_produce_double_periods() {
        let r = reading(&one(|r| {
            r.content_confirmed = 7;
            r.waiting = waiting(&[(wire::WaitReason::Ask, 3)]);
        }));
        let built = line::line(EN, Some(&r), false, false, NOW);
        assert!(
            !built.status.contains(".."),
            "no double period in status: {}",
            built.status
        );
        assert!(
            !built.accessibility_label.contains(".."),
            "no double period in accessibility_label: {}",
            built.accessibility_label
        );
        assert_eq!(
            built.status,
            "Backed up 2 minutes ago. Waiting. Tap Back up now"
        );
    }

    #[test]
    fn a_full_phone_during_restore_warns_and_offers_a_retry() {
        let mut page = Page::open(one(|r| {
            r.restoring = Some(wire::RestoreProgress {
                previews_back: 96,
                previews_total: 96,
                originals_back: 3,
                originals_total: 86,
                needs_space: true,
            });
        }));
        let card = page.card();
        assert_eq!(card.title, "Restore paused");
        assert_eq!(
            card.sentence,
            "Free up space on this phone to continue restoring files."
        );
        assert_eq!(card.action_label, "Try again");
        assert_eq!(card.tone(), wire::BackupMarkTone::Attention);
        assert_eq!(page.line().tone(), Tone::Attention);
        assert_eq!(page.line().sentence, card.sentence);
        page.say(wire::backup_home_event::Kind::BackUpNow(
            wire::backup_home_event::BackUpNow {},
        ));
        assert!(page.card().action_label.is_empty());
    }

    #[test]
    fn restoring_sets_backup_condition_to_catching_up() {
        let restoring = one(|r| {
            r.restoring = Some(wire::RestoreProgress {
                needs_space: false,
                previews_back: 10,
                previews_total: 10,
                originals_back: 3,
                originals_total: 10,
            });
        });
        let card = Page::open(restoring).card();
        assert_eq!(card.title, "Restoring");
        assert_eq!(card.sentence, "Restoring files. 3 of 10 back.");
    }
}

// ============================================================================
// One state, one sentence (#1214, P5): pairs the audit saw drawn together
// ============================================================================

mod one_state_one_sentence {
    use super::*;
    use wire::BackupClass as C;
    use wire::WaitReason as W;

    fn mini() -> wire::Destination {
        wire::Destination {
            held_bytes: 5_100 * MB,
            classes: all_held(),
            paired_at_ms: NOW - 30 * DAY,
            ..gateway(
                "gw-1",
                "Mac mini",
                Some("192.168.1.20"),
                NOW - MINUTE,
                NOW - 10 * MINUTE,
            )
        }
    }

    fn office(with: impl FnOnce(&mut wire::Destination)) -> wire::Destination {
        let mut office = wire::Destination {
            held_bytes: 4_700 * MB,
            classes: all_held(),
            paired_at_ms: NOW - 30 * DAY,
            ..gateway(
                "gw-2",
                "Office Mac",
                Some("192.168.1.21"),
                NOW - MINUTE,
                NOW - 10 * MINUTE,
            )
        };
        with(&mut office);
        office
    }

    fn paired_device(office: wire::Destination) -> wire::BackupStatusResponse {
        wire::BackupStatusResponse {
            classes: all_held(),
            total_bytes: 5 * GB,
            confirmed_bytes: 5 * GB,
            acked_at_ms: Some(NOW - 10 * MINUTE),
            ..status(vec![office])
        }
    }

    fn said(page: &Page) -> (String, String) {
        let card = page.card();
        (card.title, card.sentence)
    }

    #[test]
    fn a_device_that_passed_holds_its_size_and_nothing_it_cannot_open() {
        let data = Page::open(paired_device(office(|_| {}))).data();
        for row in &data.destinations {
            assert!(!row_line(row).contains("can’t open"), "{}", row_line(row));
        }
        assert_eq!(row_line(&data.destinations[0]), "Holds 4.7 GB");
    }

    #[test]
    fn a_device_that_does_not_know_this_phone_is_said_so_and_holds_nothing_for_the_rows() {
        let revoked = paired_device(office(|d| {
            d.pair_again = true;
            d.reach = W::PairAgain as i32;
        }));
        let page = Page::open(revoked.clone());
        assert_eq!(
            said(&page),
            (
                "Pair again".to_owned(),
                "Office Mac doesn’t recognize this phone any more.".to_owned()
            )
        );
        let data = page.data();
        for class in &data.apps {
            assert_ne!(class.status, "Backed up", "{}", class.app_id);
            assert!(!class.note.contains("Office Mac"), "{}", class.note);
        }
        assert!(
            !row_line(&data.destinations[0]).contains("Catching up")
                && !row_line(&data.destinations[0]).contains("behind"),
            "{}",
            row_line(&data.destinations[0])
        );
    }

    #[test]
    fn a_device_that_answered_and_failed_to_store_is_refusing_never_silent() {
        let full = paired_device(office(|d| {
            d.reach = W::RefusedOther as i32;
            d.last_seen_ms = NOW - MINUTE;
        }));
        let (title, reason) = said(&Page::open(full));
        assert_eq!(title, "Office Mac isn’t accepting the backup");
        assert!(!reason.contains("answer"), "{reason}");
    }

    #[test]
    fn a_device_reached_earlier_today_is_not_called_silent_for_the_day() {
        let silent = paired_device(office(|d| {
            d.reach = W::Gateway as i32;
            d.last_seen_ms = NOW - 10 * MINUTE;
            d.behind_files = 3;
        }));
        assert_eq!(
            said(&Page::open(silent)).1,
            "It hasn’t answered for 10 minutes, so check it’s awake and on this network."
        );
    }

    #[test]
    fn a_pass_that_is_running_is_the_card_and_no_device_is_called_behind_beside_it() {
        let stalled = paired_device(office(|d| {
            d.reach = W::Gateway as i32;
            d.last_seen_ms = NOW - 2 * DAY;
            d.behind_files = 12;
        }));
        let mut page = Page::open(stalled.clone());
        assert_eq!(said(&page).0, "Can’t reach Office Mac");
        page.say(wire::backup_home_event::Kind::BackUpNow(
            wire::backup_home_event::BackUpNow {},
        ));
        assert_eq!(said(&page).0, "Connecting to Office Mac");
        assert!(page.card().running);
        // A RUN CANNOT MEND A PAUSED DEVICE: that one is still named while it runs.
        let paused = paired_device(office(|d| {
            d.reach_state = wire::DestinationReach::Frozen as i32
        }));
        let mut page = Page::open(paused);
        page.say(wire::backup_home_event::Kind::BackUpNow(
            wire::backup_home_event::BackUpNow {},
        ));
        assert_eq!(page.line().status, "Office Mac is paused");
    }

    #[test]
    fn a_class_every_file_of_which_a_device_holds_is_held_there_whatever_its_records_say() {
        let mut classes = all_held();
        classes[2] = class(C::Originals, false, 67, 0, &[]);
        let mut mac = mini();
        mac.classes = vec![
            class(C::Records, false, 0, 0, &[]),
            class(C::Thumbnails, false, 67, 67, &[]),
            class(C::Originals, false, 67, 67, &[]),
        ];
        let reading = wire::BackupStatusResponse {
            classes,
            ..status(vec![mac])
        };
        let data = Page::open(reading).data();
        let originals = &data.apps[2];
        assert_eq!(originals.status, "Backed up");
        assert_eq!(originals.detail, "67 files");
        assert!(originals.note.is_empty());
        for row in &data.apps {
            assert!(
                !(row.status == "Waiting" && row.detail.contains("67 of 67")),
                "{row:?}"
            );
        }
    }
}

mod moving_the_key {
    use super::*;

    fn set(on: bool) -> wire::backup_home_event::Kind {
        wire::backup_home_event::Kind::SetKeySync(wire::backup_home_event::SetKeySync { on })
    }

    #[test]
    fn a_tap_on_the_keychain_link_asks_first_and_moves_nothing() {
        let mut page = Page::open(paired());
        page.say(set(false));
        page.serve();
        assert!(
            page.shell.synced.contains_key(secrets::SEED_KEY),
            "the key has not moved"
        );
        let data = page.data();
        assert!(data.key_synced);
        let asked = data.key_move.expect("the confirm is up");
        assert_eq!(asked.title, "Keep your recovery key off iCloud Keychain?");
        assert_eq!(
            asked.body,
            "It stays only on this phone. Save a copy, or losing this phone loses your vault."
        );
        assert_eq!(asked.confirm_label, "Keep off iCloud");
        assert!(!asked.destructive);
    }

    #[test]
    fn who_saved_a_copy_is_not_told_to_save_one_whichever_way_the_key_moves() {
        let mut page = Page::over(paired());
        page.shell
            .device
            .insert(secrets::WORDS_SAVED.to_owned(), "1".to_owned());
        page.send(E::Appeared(wire::Appeared {}));
        page.serve();
        page.say(set(false));
        let body = |page: &Page| page.data().key_move.expect("asked").body;
        assert_eq!(body(&page), "It stays only on this phone.");
        page.say(wire::backup_home_event::Kind::KeyMoveConfirmed(
            wire::backup_home_event::KeyMoveConfirmed {},
        ));
        page.serve();
        page.say(set(true));
        assert_eq!(
            body(&page),
            "If iCloud Keychain is on, your next phone can get the key too."
        );
    }

    #[test]
    fn cancel_leaves_the_key_where_it_was_and_move_moves_it() {
        let mut page = Page::open(paired());
        page.say(set(false));
        page.say(wire::backup_home_event::Kind::KeyMoveCancelled(
            wire::backup_home_event::KeyMoveCancelled {},
        ));
        page.serve();
        assert!(page.data().key_move.is_none());
        assert!(page.shell.synced.contains_key(secrets::SEED_KEY));
        // A CONFIRM WITH NOTHING ASKED does nothing.
        page.say(wire::backup_home_event::Kind::KeyMoveConfirmed(
            wire::backup_home_event::KeyMoveConfirmed {},
        ));
        page.serve();
        assert!(page.shell.synced.contains_key(secrets::SEED_KEY));

        page.say(set(false));
        page.say(wire::backup_home_event::Kind::KeyMoveConfirmed(
            wire::backup_home_event::KeyMoveConfirmed {},
        ));
        page.serve();
        assert!(!page.shell.synced.contains_key(secrets::SEED_KEY));
        let data = page.data();
        assert!(data.key_move.is_none() && !data.key_synced);
        page.say(set(true));
        let asked = page.data().key_move.expect("asked again, the other way");
        assert_eq!(asked.title, "Sync your recovery key with iCloud Keychain?");
        assert_eq!(
            asked.body,
            "If iCloud Keychain is on, your next phone can get the key too. Save a copy anyway."
        );
    }
}

#[test]
fn discovery_keeps_partial_media_counts_visible() {
    let class = wire::ClassStatus {
        class: wire::BackupClass::Originals as i32,
        total: 1000,
        held: 500,
        owed: 500,
        ..Default::default()
    };
    let mut status = status(vec![wire::Destination {
        classes: vec![class.clone()],
        ..home_laptop()
    }]);
    status.classes = vec![class];
    status.discovery_pending = 200;
    let rows = super::classes::rows(EN, &reading(&status), NOW);
    let originals = rows.iter().find(|row| row.app_id == "originals").unwrap();
    assert!(originals.detail.contains("500"), "{originals:?}");
    assert!(originals.detail.contains("1,000"), "{originals:?}");
    assert!(
        !originals.attention,
        "finding photos asks nothing of the member"
    );
}

#[test]
fn a_backup_holds_exactly_until_it_would_need_the_member() {
    use centraid_core::locker_fill::backup::Backup;
    let day = 24 * 60 * MINUTE;
    let mut waiting = steady();
    waiting.content_confirmed -= 3;
    waiting.oldest_waiting_ms = Some(NOW - day);
    let mut unseen = steady();
    unseen.destinations[0].last_seen_ms = NOW - 2 * day;
    for status in [steady(), waiting, unseen] {
        let Backup::Works { from_ms, until_ms } = line::holds(&status, NOW) else {
            panic!("it needs nobody now");
        };
        let needs = |at| line::needs_the_member(&reading(&status), at, false);
        assert!(!needs(from_ms) && !needs(until_ms));
        assert!(needs(from_ms - 1) && needs(until_ms + 1));
    }
    let mut full = steady();
    full.destinations[0].reach = wire::WaitReason::Refused as i32;
    assert_eq!(line::holds(&full, NOW), Backup::Stopped);
    let mut fresh = steady();
    fresh.acked_at_ms = None;
    assert_eq!(line::holds(&fresh, NOW), Backup::Stopped);
    assert_eq!(line::holds(&steady(), NOW + 30 * day), Backup::Stopped);
    assert_eq!(
        line::holds(&wire::BackupStatusResponse::default(), NOW),
        Backup::Off
    );
}
