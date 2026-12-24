//! `pair.laptop` and the rediscovery piece, through the door a shell uses
//! (#1135, lane H2). Ports `PairAndRestoreSpec` (the pairing half) and
//! `GatewayMatchSpec`; the matching law's own cases are unit tests beside it
//! (`pairing/matching.rs`).
//!
//! The core's answer to a pairing is injected as the `OffThreadDone` the
//! runtime would deliver, because a successful pairing needs a gateway; one
//! test lets the real core refuse a code that is not one.

use std::time::Duration;

use centraid_api_proto::core_v1 as wire;
use centraid_screens::custody::secrets::VaultSecrets;
use centraid_screens::pairing::discovery::Rediscovery;
use centraid_screens::pairing::laptop::{ANNOUNCE_PAIRED, ticket_of};
use centraid_screens::pairing::{self, routes};
use centraid_screens::testing::Driver;
use centraid_screens::{Ctx, Registry, Runtime, Screen};
use prost::Message;
use wire::pair_laptop_event::Kind as P;
use wire::pair_laptop_state::Phase;
use wire::screen_event::Kind as E;

const NUMBER: &str = "38394 36422 07209 27357 06879 57260 38834 97705 12477 24050 94056 44949";

fn runtime() -> Runtime {
    Runtime::new(
        pairing::registry(&VaultSecrets::new()),
        vec![("pair".to_owned(), routes::laptop())],
    )
}

/// A keyed vault, pairing opened.
fn keyed() -> (Driver, u64) {
    opened(Driver::keyed(runtime()))
}

fn opened(mut driver: Driver) -> (Driver, u64) {
    driver.start();
    let id = driver.navigation.as_ref().unwrap().tabs[0].entries[0].instance;
    (driver, id)
}

fn state(driver: &Driver, id: u64) -> wire::PairLaptopState {
    match &driver.view(id).kind {
        Some(wire::view_state::Kind::PairLaptop(state)) => state.clone(),
        other => panic!("not the pairing screen: {other:?}"),
    }
}

fn event(driver: &mut Driver, id: u64, kind: P) {
    driver.send(
        id,
        E::PairLaptop(wire::PairLaptopEvent { kind: Some(kind) }),
    );
}

fn typed(driver: &mut Driver, id: u64, text: &str) {
    if !state(driver, id).type_label.is_empty() {
        event(
            driver,
            id,
            P::TypeInstead(wire::pair_laptop_event::TypeInstead {}),
        );
    }
    event(
        driver,
        id,
        P::Typed(wire::pair_laptop_event::PayloadTyped {
            text: text.to_owned(),
        }),
    );
}

fn primary(driver: &mut Driver, id: u64) {
    event(driver, id, P::Primary(wire::pair_laptop_event::Primary {}));
}

fn scanned(driver: &mut Driver, id: u64, text: &str) {
    driver.send(
        id,
        E::EffectResult(wire::EffectResult {
            effect_id: 0,
            outcome: Some(wire::effect_result::Outcome::CodeScanned(
                wire::CodeScanned {
                    text: text.to_owned(),
                },
            )),
        }),
    );
}

/// What the runtime delivers when the core answered the pairing.
fn answered(driver: &mut Driver, id: u64, tag: &str, called: wire::VaultCalled) {
    driver.send(
        id,
        E::OffThreadDone(wire::OffThreadDone {
            tag: tag.to_owned(),
            bytes: called.encode_to_vec(),
        }),
    );
}

fn paired_with(label: &str, address: &str, safety: &str) -> wire::VaultCalled {
    wire::VaultCalled {
        response: wire::Response {
            kind: Some(wire::response::Kind::PairPhone(wire::PairResponse {
                credentials_to_store: Vec::new(),
                safety_number: safety.to_owned(),
                destination: Some(wire::Destination {
                    label: label.to_owned(),
                    addrs: if address.is_empty() {
                        Vec::new()
                    } else {
                        vec![address.to_owned()]
                    },
                    ..Default::default()
                }),
                tokens: Vec::new(),
            })),
        }
        .encode_to_vec(),
        error: None,
    }
}

/// A pairing answer that carries the token the core minted, as the core's `pair_phone` does.
fn paired_with_token(vault: &str, gateway: &str, token: &str) -> wire::VaultCalled {
    let mut called = paired_with("Home laptop", "192.168.1.20:7443", "12345 67890");
    let mut response = wire::Response::decode(called.response.as_slice()).expect("a response");
    if let Some(wire::response::Kind::PairPhone(paired)) = response.kind.as_mut() {
        paired.tokens = vec![wire::GatewayToken {
            vault_id: vault.to_owned(),
            gateway_id: gateway.to_owned(),
            token: token.to_owned(),
        }];
    }
    called.response = response.encode_to_vec();
    called
}

fn refused(code: wire::ErrorCode) -> wire::VaultCalled {
    wire::VaultCalled {
        response: Vec::new(),
        error: Some(wire::Error {
            code: code as i32,
            ..Default::default()
        }),
    }
}

/// Whether the screen asked the shell to open the re-key of the words in pairing's terms.
fn rekey_opened(driver: &Driver) -> bool {
    driver.effects.iter().any(|request| {
        matches!(
            request.effect.as_ref().and_then(|e| e.kind.as_ref()),
            Some(wire::effect::Kind::OpenRoute(open))
                if open.route.as_ref() == Some(&centraid_screens::custody::routes::rekey_for_pairing())
        )
    })
}

fn announced(driver: &Driver, topic: &str) -> bool {
    driver.effects.iter().any(|request| {
        matches!(
            request.effect.as_ref().and_then(|e| e.kind.as_ref()),
            Some(wire::effect::Kind::Announce(a)) if a.topic == topic
        )
    })
}

/// Typed `eyJ2` and pairing: the screen is waiting on the core.
fn pairing(driver: &mut Driver, id: u64) {
    typed(driver, id, r#"{"v":1}"#);
    assert_eq!(state(driver, id).phase, Phase::Pairing as i32);
}

#[test]
fn opening_asks_whether_the_vault_can_pair_a_keyed_one_waits_for_the_code_an_unkeyed_one_needs_its_words()
 {
    let (driver, id) = keyed();
    let ready = state(&driver, id);
    assert_eq!(ready.phase, Phase::Waiting as i32);
    assert_eq!(ready.command, "centraid-gateway pair");
    assert_eq!(ready.title, "Pair with your backup device");
    assert_eq!(ready.primary_label, "Scan QR code");
    assert_eq!(ready.type_label, "Type the code instead");
    assert_eq!(ready.payload_label, "");
    assert_eq!(ready.secondary_label, "Cancel");
    assert!(ready.primary_enabled);

    let (driver, id) = opened(Driver::with_runtime(runtime()));
    let words = state(&driver, id);
    assert_eq!(words.phase, Phase::NeedsWords as i32);
    assert_eq!(
        words.notice,
        "This vault is open without your recovery key. Enter it, then pair."
    );
    assert_eq!(words.title, "Enter your recovery key first");

    let (driver, id) = opened(Driver::unfounded(runtime()));
    let none = state(&driver, id);
    assert_eq!(none.phase, Phase::NeedsWords as i32);
    assert_eq!(
        none.notice,
        "Make a vault on this phone first, then pair it with your backup device."
    );
    // No vault keeps the screen's own title over its one sentence.
    assert_eq!(none.title, "Pair with your backup device");
}

#[test]
fn a_vault_that_opened_without_its_words_is_offered_them_back_and_the_tap_finishes_the_pairing() {
    // LOCKER'S WALL HAS THE SAME DOOR (#1047 E1): the label is the state's, so
    // the view draws a control only where Rust put one.
    let (mut driver, id) = opened(Driver::with_runtime(runtime()));
    let needs = state(&driver, id);
    assert_eq!(needs.words_label, "Enter your recovery key");
    assert_eq!(needs.primary_label, "Done");
    event(
        &mut driver,
        id,
        P::Words(wire::pair_laptop_event::WordsTapped {}),
    );
    assert!(state(&driver, id).finished);
    // THE WORDS' PAGE IS RUST'S TO NAME: the shell pushes the route, it spells none.
    assert!(rekey_opened(&driver));

    // NO VAULT, NO WORDS TO ENTER: no door, and a stray tap changes nothing.
    let (mut driver, id) = opened(Driver::unfounded(runtime()));
    assert_eq!(state(&driver, id).words_label, "");
    event(
        &mut driver,
        id,
        P::Words(wire::pair_laptop_event::WordsTapped {}),
    );
    assert!(!state(&driver, id).finished);
    assert!(!rekey_opened(&driver));

    // Nor anywhere else the door is not drawn.
    let (mut driver, id) = keyed();
    assert_eq!(state(&driver, id).words_label, "");
    event(
        &mut driver,
        id,
        P::Words(wire::pair_laptop_event::WordsTapped {}),
    );
    assert_eq!(state(&driver, id).phase, Phase::Waiting as i32);
    assert!(!state(&driver, id).finished);
}

#[test]
fn scan_asks_the_shell_to_read_a_code_and_a_code_read_pairs_at_once() {
    let (mut driver, id) = keyed();
    event(
        &mut driver,
        id,
        P::Scan(wire::pair_laptop_event::ScanTapped {}),
    );
    let asked = driver.effects.remove(0);
    // The camera screen's "choose a photo" control is worded here.
    match asked.effect.and_then(|e| e.kind) {
        Some(wire::effect::Kind::ScanCode(scan)) => assert_eq!(scan.photo_label, "Choose a photo"),
        other => panic!("not a scan: {other:?}"),
    }
    // The machine moves only on what comes back.
    assert_eq!(state(&driver, id).phase, Phase::Waiting as i32);

    scanned(&mut driver, id, "eyJ2IjoyfQ");
    let pairing = state(&driver, id);
    assert_eq!(pairing.phase, Phase::Pairing as i32);
    assert_eq!(pairing.progress, "Pairing with your backup device…");
    assert!(
        !pairing.body.is_empty() && !pairing.command.is_empty(),
        "the page stands as it was"
    );
    assert_eq!(pairing.setup_label, "", "nothing leads away while it works");
    // The field is not drawn while the core works.
    assert_eq!(pairing.payload_label, "");
    assert_eq!(pairing.scan_label, "");

    // A scan the member backs out of sends nothing at all, and Scan asks
    // nothing where there is no field (NEEDS_WORDS).
    let (mut driver, id) = opened(Driver::with_runtime(runtime()));
    event(
        &mut driver,
        id,
        P::Scan(wire::pair_laptop_event::ScanTapped {}),
    );
    assert!(driver.effects.is_empty());
}

#[test]
fn a_photo_with_no_square_in_it_says_so_and_keeps_the_field_nothing_is_spent() {
    let (mut driver, id) = keyed();
    typed(&mut driver, id, "HA1F-AC0D");
    scanned(&mut driver, id, "");
    let unread = state(&driver, id);
    assert_eq!(unread.phase, Phase::Waiting as i32);
    assert_eq!(
        unread.notice,
        "No readable QR code in that photo. Choose a sharper one, or type the code."
    );
    assert_eq!(unread.payload, "HA1F-AC0D");
    assert_eq!(unread.scan_label, "Scan QR code");

    // Typing again clears the sentence, as it clears every other one.
    typed(&mut driver, id, "half a code.");
    assert_eq!(state(&driver, id).notice, "");

    // Heard only while the field is drawn.
    pairing(&mut driver, id);
    scanned(&mut driver, id, "");
    assert_eq!(state(&driver, id).phase, Phase::Pairing as i32);
    assert_eq!(state(&driver, id).notice, "");
}

#[test]
fn the_code_is_trimmed_the_terminals_pair_label_is_dropped_and_nothing_else_is_judged_here() {
    // THE CORE OWNS THE PAYLOAD'S SHAPE. A screen that validated it would be a
    // second parser for a format it does not own.
    assert_eq!(ticket_of("  eyJ2IjoxfQ  "), "eyJ2IjoxfQ");
    assert_eq!(ticket_of("pair      eyJ2IjoxfQ\n"), "eyJ2IjoxfQ");
    assert_eq!(
        ticket_of("pairing-is-not-a-label"),
        "pairing-is-not-a-label"
    );
    assert_eq!(ticket_of("pair"), "pair");

    // The core reads what was sent, not what was typed: "pair abc" reaches it
    // as "abc", which is not a code, and the real core says so.
    let (mut driver, id) = keyed();
    typed(&mut driver, id, "pair  {\"v\":1}");
    primary(&mut driver, id);
    assert_eq!(state(&driver, id).phase, Phase::Pairing as i32);
    driver.pump(Duration::from_secs(10));
    let failed = state(&driver, id);
    assert_eq!(failed.phase, Phase::Failed as i32);
    assert_eq!(
        failed.notice,
        "That isn’t a code from your backup device. Check it and type it again, or run “centraid-gateway pair” for a new one."
    );
}

#[test]
fn an_empty_box_is_answered_here_because_there_is_nothing_to_send() {
    let (mut driver, id) = keyed();
    typed(&mut driver, id, "   ");
    // The primary is off while the box holds nothing; a tap that arrives anyway
    // is answered with the sentence.
    assert!(!state(&driver, id).primary_enabled);
    primary(&mut driver, id);
    let step = state(&driver, id);
    assert_eq!(step.phase, Phase::Waiting as i32);
    assert_eq!(
        step.notice,
        "Type the 8-character code from your backup device."
    );
}

#[test]
fn paired_shows_the_safety_number_to_compare_and_names_the_gateway() {
    let (mut driver, id) = keyed();
    pairing(&mut driver, id);
    answered(
        &mut driver,
        id,
        "pair",
        paired_with("Home laptop", "192.168.1.20:7443", NUMBER),
    );
    let paired = state(&driver, id);
    assert_eq!(paired.phase, Phase::Paired as i32);
    // THE DIGITS, VERBATIM — every group, as the gateway prints them.
    assert_eq!(paired.safety_number, NUMBER);
    // THE SAME DIGITS AS GROUPS, one per five, in order and none dropped, for a
    // shell to lay out; and what matching means, under its label.
    assert_eq!(paired.safety_groups.join(" "), NUMBER);
    assert_eq!(paired.safety_groups.len(), NUMBER.split(' ').count());
    assert_eq!(paired.safety_label, "Safety number");
    assert_eq!(
        paired.safety_hint,
        "The same number on both screens means nobody is in between."
    );
    assert_eq!(paired.command, "");
    // v2 CARRIES NO HEX ID TO LEAK: the answer is the gateway's own label and
    // the address it was reached at, and the body names both.
    assert_eq!(
        paired.body,
        "Compare this with the safety number shown on Home laptop (192.168.1.20:7443)."
    );
    assert_eq!(
        paired.joined.as_ref().map(|mark| (mark.lit, mark.coming)),
        Some((2, 0)),
        "this phone's mark joins the device's tile with room B lit"
    );
    assert_eq!(paired.joined_device, "Home laptop");
    assert_eq!(paired.payload, "");
    assert_eq!(paired.title, "Check it’s your backup device");
    assert_eq!(paired.primary_label, "They match");
    // The Backup screen and the shell's pins are told once.
    assert!(announced(&driver, ANNOUNCE_PAIRED));
    primary(&mut driver, id);
    assert!(state(&driver, id).finished);
}

#[test]
fn a_pairing_asks_the_pass_service_for_the_first_backup_and_a_refusal_asks_nothing() {
    let secrets = VaultSecrets::new();
    let mut driver = Driver::keyed(Runtime::new(
        pairing::registry(&secrets),
        vec![("pair".to_owned(), routes::laptop())],
    ));
    driver.start();
    let id = driver.navigation.as_ref().unwrap().tabs[0].entries[0].instance;
    let asked = || secrets.conductor().is_asked(wire::pass_asked::Ask::Paired);
    pairing(&mut driver, id);
    answered(
        &mut driver,
        id,
        "pair",
        refused(wire::ErrorCode::Unauthorized),
    );
    assert!(!asked(), "a refused pairing starts nothing");
    typed(&mut driver, id, r#"{"v":1}"#);
    answered(&mut driver, id, "pair", paired_with("", "", NUMBER));
    assert!(
        asked(),
        "a pairing writes no vault table: it asks for its own pass"
    );
}

#[test]
fn a_failed_pairing_announces_nothing_and_a_paired_one_announces_once() {
    let (mut driver, id) = keyed();
    pairing(&mut driver, id);
    answered(
        &mut driver,
        id,
        "pair",
        refused(wire::ErrorCode::Unauthorized),
    );
    assert!(!announced(&driver, ANNOUNCE_PAIRED));
    // THE SAME TEXT, AGAIN.
    typed(&mut driver, id, r#"{"v":1}"#);
    assert_eq!(state(&driver, id).phase, Phase::Pairing as i32);
    answered(&mut driver, id, "pair", paired_with("", "", NUMBER));
    let count = |driver: &Driver| {
        driver
            .effects
            .iter()
            .filter(|request| {
                matches!(
                    request.effect.as_ref().and_then(|e| e.kind.as_ref()),
                    Some(wire::effect::Kind::Announce(a)) if a.topic == ANNOUNCE_PAIRED
                )
            })
            .count()
    };
    assert_eq!(count(&driver), 1);
    // A late second answer is not heard.
    answered(&mut driver, id, "pair", paired_with("", "", NUMBER));
    assert_eq!(count(&driver), 1);
}

#[test]
fn nothing_to_compare_is_a_failure_to_retry_never_a_pairing_shown() {
    // THE COMPARISON IS THE WHOLE SECURITY PROPERTY. A screen asking a member
    // to compare a blank is worse than one that refused.
    let (mut driver, id) = keyed();
    pairing(&mut driver, id);
    answered(&mut driver, id, "pair", paired_with("Home laptop", "", " "));
    let failed = state(&driver, id);
    assert_eq!(failed.phase, Phase::Failed as i32);
    assert_eq!(
        failed.notice,
        "Couldn’t verify your backup device, so it didn’t pair. Try again."
    );
    assert_eq!(failed.safety_number, "");
    assert!(!announced(&driver, ANNOUNCE_PAIRED));
}

#[test]
fn a_gateway_that_answered_and_refused_is_not_one_that_did_not_answer_each_refusal_says_its_own_remedy()
 {
    // #1047 E5: a spent or unknown pairing code is not "your gateway did not
    // answer", which would send a member to wake a gateway that is awake.
    let silent = "Your backup device didn’t answer. Check it is awake and on the same network as this phone, then try again.";
    for (code, sentence) in [
        (
            wire::ErrorCode::Unauthorized,
            "That code didn’t work. Type the one your computer shows now.",
        ),
        (
            wire::ErrorCode::InvalidRequest,
            "That isn’t a code from your backup device. Check it and type it again, or run “centraid-gateway pair” for a new one.",
        ),
        (
            wire::ErrorCode::PairingCodeExpired,
            "That code didn’t work. Type the one your computer shows now.",
        ),
        (
            wire::ErrorCode::PairingCodeNotFound,
            "Couldn’t find a computer with that code. Type the one it shows now, and check this phone and the computer are both online.",
        ),
        (wire::ErrorCode::PeerUnreachable, silent),
        // Anything this build does not name is read as silence.
        (wire::ErrorCode::Timeout, silent),
        (
            wire::ErrorCode::VaultMoved,
            "This vault moved to your other phone. Restore it with your recovery key to pair here.",
        ),
    ] {
        let (mut driver, id) = keyed();
        pairing(&mut driver, id);
        answered(&mut driver, id, "pair", refused(code));
        let failed = state(&driver, id);
        assert_eq!(failed.phase, Phase::Failed as i32, "{code:?}");
        assert_eq!(failed.notice, sentence, "{code:?}");
        assert_eq!(failed.title, "Pair with your backup device");
    }
    // No answer at all, and an answer that is not a pairing, are silence too.
    let (mut driver, id) = keyed();
    pairing(&mut driver, id);
    answered(
        &mut driver,
        id,
        "pair",
        wire::VaultCalled {
            response: Vec::new(),
            error: None,
        },
    );
    assert_eq!(
        state(&driver, id).notice,
        "Your backup device didn’t answer. Check it is awake and on the same network as this phone, then try again."
    );

    // THE MEMBER CAN TYPE A NEW CODE straight into the failed screen.
    let (mut driver, id) = keyed();
    pairing(&mut driver, id);
    answered(
        &mut driver,
        id,
        "pair",
        refused(wire::ErrorCode::Unauthorized),
    );
    let failed = state(&driver, id);
    assert_eq!(failed.primary_label, "Pair");
    assert_eq!(failed.payload_label, "Pairing code");
    typed(&mut driver, id, "k7qm4xpd");
    let waiting = state(&driver, id);
    assert_eq!(waiting.notice, "");
    assert_eq!(waiting.phase, Phase::Waiting as i32);
    assert!(waiting.primary_enabled);
}

#[test]
fn a_moved_vault_is_refused_with_nothing_to_retry_no_field_no_scan_no_try_again_and_one_done() {
    // THE ACTION THAT CAN SUCCEED, OR NONE (#1080 receipt, "for the owner").
    // `VAULT_MOVED` means another phone holds this vault's writer epoch, so the
    // same pairing and a fresh code are answered the same way.
    let (mut driver, id) = keyed();
    pairing(&mut driver, id);
    answered(
        &mut driver,
        id,
        "pair",
        refused(wire::ErrorCode::VaultMoved),
    );
    let moved = state(&driver, id);
    assert_eq!(moved.phase, Phase::Failed as i32);
    assert_eq!(
        moved.notice,
        "This vault moved to your other phone. Restore it with your recovery key to pair here."
    );
    assert_eq!(moved.primary_label, "Done");
    assert_ne!(moved.primary_label, "Try again");
    assert_eq!(moved.payload_label, "");
    assert_eq!(moved.payload, "");
    assert_eq!(moved.scan_label, "");
    assert_eq!(moved.secondary_label, "");
    assert_eq!(moved.body, "");
    assert!(moved.primary_enabled);

    // NOTHING TYPED OR SCANNED CHANGES IT, and nothing is sent.
    typed(&mut driver, id, r#"{"v":2}"#);
    assert_eq!(state(&driver, id).notice, moved.notice);
    event(
        &mut driver,
        id,
        P::Scan(wire::pair_laptop_event::ScanTapped {}),
    );
    assert!(driver.effects.iter().all(|request| !matches!(
        request.effect.as_ref().and_then(|e| e.kind.as_ref()),
        Some(wire::effect::Kind::ScanCode(_))
    )));
    scanned(&mut driver, id, "eyJ2");
    assert_eq!(state(&driver, id).phase, Phase::Failed as i32);

    // DONE CLOSES, and pairs nothing.
    primary(&mut driver, id);
    assert!(state(&driver, id).finished);

    // A SCREEN OPENED AGAIN STARTS CLEAN: the bar does not outlive the page.
    let (driver, id) = opened(Driver::keyed(runtime()));
    let fresh = state(&driver, id);
    assert_eq!(fresh.phase, Phase::Waiting as i32);
    assert_eq!(fresh.primary_label, "Scan QR code");
}

fn cancel(driver: &mut Driver, id: u64) {
    event(
        driver,
        id,
        P::Secondary(wire::pair_laptop_event::Secondary {}),
    );
}

#[test]
fn cancel_leaves_the_page_and_while_pairing_stops_the_attempt() {
    let (mut driver, id) = keyed();
    cancel(&mut driver, id);
    assert!(state(&driver, id).finished);

    let (mut driver, id) = keyed();
    typed(&mut driver, id, "k7qm4xpd");
    primary(&mut driver, id);
    assert_eq!(state(&driver, id).secondary_label, "Cancel");
    cancel(&mut driver, id);
    let stopping = state(&driver, id);
    assert_eq!(stopping.phase, Phase::Pairing as i32);
    assert_eq!(stopping.progress, "Stopping…");
    assert_eq!(stopping.secondary_label, "");
    answered(&mut driver, id, "pair", refused(wire::ErrorCode::Cancelled));
    let back = state(&driver, id);
    assert_eq!(back.phase, Phase::Waiting as i32);
    assert_eq!(back.payload, "K7QM-4XPD");
    assert_eq!(back.notice, "");
    assert!(back.primary_enabled && !back.finished);
}

#[test]
fn a_pairing_that_landed_before_the_stop_still_shows_its_numbers() {
    let (mut driver, id) = keyed();
    typed(&mut driver, id, "k7qm4xpd");
    primary(&mut driver, id);
    cancel(&mut driver, id);
    answered(
        &mut driver,
        id,
        "pair",
        paired_with("Home laptop", "192.168.1.20:7443", NUMBER),
    );
    let landed = state(&driver, id);
    assert_eq!(landed.phase, Phase::Paired as i32);
    assert_eq!(landed.reject_label, "They don’t match");
}

#[test]
fn the_guide_that_backup_opens_goes_on_to_pairing_in_the_same_place() {
    let mut route = routes::laptop();
    route.args = Some(wire::route::Args::PairLaptop(wire::PairLaptopRoute {
        guide: true,
        ..Default::default()
    }));
    let runtime = |route: &wire::Route| {
        Runtime::new(
            pairing::registry(&VaultSecrets::new()),
            vec![("pair".to_owned(), route.clone())],
        )
    };
    let (mut driver, id) = opened(Driver::keyed(runtime(&route)));
    assert!(state(&driver, id).guide.is_some());
    primary(&mut driver, id);
    let pairing = state(&driver, id);
    assert!(pairing.guide.is_none() && !pairing.finished);
    assert_eq!(pairing.primary_label, "Scan QR code");

    let (mut driver, id) = opened(Driver::keyed(runtime(&route)));
    cancel(&mut driver, id);
    assert!(state(&driver, id).finished, "the guide was the whole page");
}

#[test]
fn the_screen_opens_by_its_route_from_another_area() {
    let route = routes::laptop();
    assert_eq!(route.screen, "pair.laptop");
    let mut driver = Driver::keyed(Runtime::new(
        pairing::registry(&VaultSecrets::new()),
        vec![("home".to_owned(), routes::laptop())],
    ));
    driver.start();
    // Pushed a second time, as a Backup row's route would be.
    let id = driver.push("home", route);
    assert_eq!(state(&driver, id).phase, Phase::Waiting as i32);
}

// ---- rediscovery -----------------------------------------------------------

/// A screen that follows a paired gateway to its new addresses, as the Backup
/// screen or a pass service would.
struct Follower {
    follow: Rediscovery,
    asked: usize,
    heard: usize,
}

impl Screen for Follower {
    fn update(&mut self, event: wire::ScreenEvent, ctx: &Ctx) -> Vec<wire::Effect> {
        match event.kind {
            Some(E::Appeared(_)) => return self.follow.start(),
            Some(E::EffectResult(result)) => {
                if let Some(wire::effect_result::Outcome::GatewaysSighted(sighted)) = result.outcome
                {
                    self.follow.sighted(ctx, &sighted);
                    self.asked = self.follow.pending();
                }
            }
            Some(E::OffThreadDone(done)) => {
                if self.follow.heard(&done) {
                    self.heard += 1;
                }
            }
            Some(E::Left(_)) => return self.follow.stop(),
            _ => {}
        }
        Vec::new()
    }

    fn view(&self, _ctx: &Ctx) -> wire::ViewState {
        wire::ViewState {
            kind: Some(wire::view_state::Kind::Transfer(wire::TransferView {
                title: format!("asked {} heard {}", self.asked, self.heard),
                ..Default::default()
            })),
            ..Default::default()
        }
    }
}

fn follower() -> Driver {
    Driver::with_runtime(Runtime::new(
        Registry::default().with("follower", |_| {
            Some(Box::new(Follower {
                follow: Rediscovery::default(),
                asked: 0,
                heard: 0,
            }) as Box<dyn Screen>)
        }),
        vec![(
            "f".to_owned(),
            wire::Route {
                screen: "follower".to_owned(),
                ..Default::default()
            },
        )],
    ))
}

fn id_of(byte: &str) -> String {
    byte.repeat(32)
}

fn sighting(name: &str, gw: &str, addresses: &[&str]) -> wire::GatewaySighting {
    wire::GatewaySighting {
        service_name: name.to_owned(),
        txt: [("gw".to_owned(), gw.to_owned())].into(),
        addresses: addresses.iter().map(|a| (*a).to_owned()).collect(),
    }
}

fn record(driver: &Driver, gateway_id: &str, addrs: &[&str]) {
    let ledger = centraid_vault::backup::state::DeviceState::open_beside(driver.handle.path())
        .expect("the device state opens");
    ledger
        .add_gateway(&centraid_vault::backup::state::Gateway::paired(
            gateway_id.to_owned(),
            addrs.iter().map(|a| (*a).to_owned()).collect(),
            None,
            false,
            "Home laptop".to_owned(),
            1,
            1,
        ))
        .expect("the destination is recorded");
}

fn sight(driver: &mut Driver, id: u64, sightings: Vec<wire::GatewaySighting>) {
    driver.send(
        id,
        E::EffectResult(wire::EffectResult {
            effect_id: 0,
            outcome: Some(wire::effect_result::Outcome::GatewaysSighted(
                wire::GatewaysSighted { sightings },
            )),
        }),
    );
}

fn title(driver: &Driver, id: u64) -> String {
    driver.transfer_view(id).title.clone()
}

fn started() -> (Driver, u64) {
    let (driver, id) = opened(follower());
    // The browse is asked for under the screen that wants it.
    let browse = driver.effects.iter().find_map(|request| {
        match request.effect.as_ref().and_then(|e| e.kind.as_ref()) {
            Some(wire::effect::Kind::BrowseGateways(browse)) => Some(*browse),
            _ => None,
        }
    });
    let browse = browse.expect("a browse is asked for");
    assert!(browse.on);
    assert_eq!(browse.window_ms, 4_000);
    assert_eq!(browse.repeat_ms, 30_000);
    (driver, id)
}

#[test]
fn a_rediscovery_offers_only_the_paired_gateways_new_addresses() {
    let (mut driver, id) = started();
    record(&driver, &id_of("ab"), &["192.168.1.20:7443"]);
    sight(
        &mut driver,
        id,
        vec![
            sighting("a", &id_of("ab"), &["192.168.1.44:7443"]),
            sighting("b", &id_of("cd"), &["192.168.1.99:7443"]),
        ],
    );
    assert_eq!(title(&driver, id), "asked 1 heard 0");
    driver.pump(Duration::from_secs(15));
    assert_eq!(title(&driver, id), "asked 1 heard 1");
}

#[test]
fn a_browse_that_finds_nothing_and_no_paired_gateway_offer_the_core_nothing() {
    let (mut driver, id) = started();
    record(&driver, &id_of("ab"), &[]);
    sight(&mut driver, id, vec![]);
    assert_eq!(title(&driver, id), "asked 0 heard 0");

    // A sighting that carries no id the rule can compare is nobody's.
    sight(
        &mut driver,
        id,
        vec![wire::GatewaySighting {
            service_name: format!("centraid-gateway-{}", &id_of("ab")[..8]),
            txt: Default::default(),
            addresses: vec!["192.168.1.44:7443".to_owned()],
        }],
    );
    assert_eq!(title(&driver, id), "asked 0 heard 0");

    // With no paired gateway there is nothing to follow.
    let (mut driver, id) = started();
    sight(
        &mut driver,
        id,
        vec![sighting("a", &id_of("ab"), &["192.168.1.44:7443"])],
    );
    assert_eq!(title(&driver, id), "asked 0 heard 0");
}

#[test]
fn a_browse_is_asked_for_once_and_ended_on_request() {
    let mut follow = Rediscovery::default();
    let on = follow.start();
    assert_eq!(on.len(), 1);
    assert!(follow.start().is_empty(), "a second start asks nothing");
    assert!(follow.browsing());
    let off = follow.stop();
    assert!(matches!(
        off[0].kind,
        Some(wire::effect::Kind::BrowseGateways(wire::BrowseGateways {
            on: false,
            ..
        }))
    ));
    assert!(follow.stop().is_empty());
    // Sightings that arrive after the browse ended are not acted on.
    assert_eq!(follow.refreshed(), 0);
}

#[test]
fn a_pairing_writes_its_token_to_the_device_store_so_a_restart_does_not_ask_to_pair_again() {
    let (mut driver, id) = keyed();
    pairing(&mut driver, id);
    let (vault, gateway, token) = ("a1".repeat(32), "b2".repeat(16), "7f".repeat(32));
    answered(
        &mut driver,
        id,
        "pair",
        paired_with_token(&vault, &gateway, &token),
    );
    assert_eq!(state(&driver, id).phase, Phase::Paired as i32);
    // THE TOKEN IS WRITTEN under its documented key, to the device store and never the synchronised one.
    let written: Vec<wire::SecretOp> = driver
        .effects
        .iter()
        .filter_map(|request| match request.effect.as_ref()?.kind.as_ref()? {
            wire::effect::Kind::Secrets(batch) => Some(batch.ops.clone()),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(written.len(), 1, "{written:?}");
    assert_eq!(written[0].key, format!("gateway-token.{vault}.{gateway}"));
    assert_eq!(written[0].value, token.as_bytes());
    assert_eq!(written[0].store, wire::SecretStore::Device as i32);
    assert_eq!(written[0].op, wire::secret_op::Op::Set as i32);
}

#[test]
fn the_main_field_is_the_short_code_with_eight_cells_and_an_incomplete_one_is_not_sent() {
    let (mut driver, id) = keyed();
    typed(&mut driver, id, "");
    let ready = state(&driver, id);
    assert_eq!(ready.payload_label, "Pairing code");
    assert_eq!(ready.payload_placeholder, "K7QM-4XPD");
    assert_eq!(ready.code_slots, 8);
    assert_eq!(
        ready.body,
        "On your computer, run this and keep its code on screen."
    );
    assert_eq!(ready.command, "centraid-gateway pair");
    assert_eq!(ready.title, "Pair with your backup device");
    assert!(!ready.primary_enabled);

    typed(&mut driver, id, "K7QM");
    assert!(!state(&driver, id).primary_enabled);
    primary(&mut driver, id);
    let wrong = state(&driver, id);
    assert_eq!(wrong.phase, Phase::Waiting as i32);
    assert_eq!(
        wrong.notice,
        "That isn’t a pairing code. It is 8 letters and numbers, like K7QM-4XPD. Check it and type it again."
    );
    assert_eq!(wrong.payload, "K7QM");

    typed(&mut driver, id, "K7QM-4XPD");
    assert!(state(&driver, id).primary_enabled);
}

#[test]
fn a_pasted_pairing_text_pairs_at_once_and_never_shows_in_the_code_field() {
    let (mut driver, id) = keyed();
    typed(&mut driver, id, "pair      {\"v\":1}");
    let sent = state(&driver, id);
    assert_eq!(sent.phase, Phase::Pairing as i32);
    assert_eq!(sent.payload, "");
    driver.pump(Duration::from_secs(10));
    let failed = state(&driver, id);
    assert_eq!(failed.phase, Phase::Failed as i32);
    assert_eq!(
        failed.notice,
        "That isn’t a code from your backup device. Check it and type it again, or run “centraid-gateway pair” for a new one."
    );
}

#[test]
fn a_failure_keeps_the_code_until_the_member_changes_it() {
    for code in [
        wire::ErrorCode::PairingCodeExpired,
        wire::ErrorCode::PairingCodeNotFound,
        wire::ErrorCode::Unauthorized,
        wire::ErrorCode::InvalidRequest,
        wire::ErrorCode::PeerUnreachable,
    ] {
        let (mut driver, id) = keyed();
        typed(&mut driver, id, "k7qm4xpd");
        primary(&mut driver, id);
        answered(&mut driver, id, "pair", refused(code));
        let failed = state(&driver, id);
        assert_eq!(failed.phase, Phase::Failed as i32, "{code:?}");
        assert_eq!(failed.title, "Pair with your backup device");
        assert_eq!(failed.primary_label, "Pair");
        assert_eq!(failed.payload, "K7QM-4XPD", "{code:?}");
        assert!(failed.primary_enabled, "{code:?}");
        assert_eq!(failed.code_slots, 8);
        typed(&mut driver, id, "k7qm4xp");
        assert_eq!(state(&driver, id).notice, "", "{code:?}");
    }
}

#[test]
fn the_code_field_formats_as_it_is_typed_and_forgives_case_and_look_alikes() {
    let (mut driver, id) = keyed();
    for (typed_text, shown) in [
        ("k7qm", "K7QM"),
        ("k7qm4", "K7QM-4"),
        ("k7qm-4xpd", "K7QM-4XPD"),
        ("k7qm 4xpd", "K7QM-4XPD"),
        ("kolm1lxp", "K01M-11XP"),
        ("K7QM-4XPD99", "K7QM-4XPD"),
        ("k7qu", "K7Q"),
    ] {
        typed(&mut driver, id, typed_text);
        assert_eq!(state(&driver, id).payload, shown, "{typed_text}");
    }
}

#[test]
fn the_camera_is_the_first_thing_offered_and_the_code_is_one_tap_away() {
    let (mut driver, id) = keyed();
    let ready = state(&driver, id);
    assert_eq!(ready.payload_label, "");
    assert_eq!(ready.primary_label, "Scan QR code");
    assert_eq!(ready.setup_label, "Need to set up the computer?");
    typed(&mut driver, id, "");
    let asking = state(&driver, id);
    assert_eq!(asking.payload_label, "Pairing code");
    assert_eq!(asking.scan_label, "Scan QR code");
    assert_eq!(asking.primary_label, "Pair");
}

#[test]
fn the_setup_guide_opens_over_the_pairing_and_closes_back_to_it() {
    let (mut driver, id) = keyed();
    event(
        &mut driver,
        id,
        P::Setup(wire::pair_laptop_event::SetupTapped {}),
    );
    let guide = state(&driver, id).guide.expect("the guide");
    assert_eq!(guide.title, "Set up your computer");
    assert_eq!(guide.steps.len(), 3);
    event(
        &mut driver,
        id,
        P::Secondary(wire::pair_laptop_event::Secondary {}),
    );
    let back = state(&driver, id);
    assert!(back.guide.is_none() && !back.finished);
}

#[test]
fn a_forget_the_core_refuses_keeps_the_paired_page_and_says_so() {
    let (mut driver, id) = keyed();
    pairing(&mut driver, id);
    answered(
        &mut driver,
        id,
        "pair",
        paired_with("Home laptop", "192.168.1.20:7443", NUMBER),
    );
    event(
        &mut driver,
        id,
        P::Mismatched(wire::pair_laptop_event::Mismatched {}),
    );
    driver.pump(Duration::from_secs(10));
    let held = state(&driver, id);
    assert_eq!(held.phase, Phase::Paired as i32);
    assert!(!held.notice.is_empty() && !held.finished);
}

#[test]
fn they_dont_match_forgets_the_pairing_and_says_what_the_computer_may_keep() {
    for (revoked, rest) in [
        (true, ""),
        (
            false,
            " It may also still accept this phone until you remove this phone on it.",
        ),
    ] {
        they_dont_match(
            revoked,
            &format!(
                "The safety numbers didn’t match, so this phone forgot that computer. It may keep an encrypted copy of what was already backed up, which it can’t open without your recovery key.{rest}"
            ),
        );
    }
}

fn they_dont_match(revoked: bool, notice: &str) {
    let (mut driver, id) = keyed();
    pairing(&mut driver, id);
    answered(
        &mut driver,
        id,
        "pair",
        paired_with("Home laptop", "192.168.1.20:7443", NUMBER),
    );
    assert_eq!(state(&driver, id).reject_label, "They don’t match");
    assert_eq!(state(&driver, id).secondary_label, "");
    event(
        &mut driver,
        id,
        P::Secondary(wire::pair_laptop_event::Secondary {}),
    );
    assert!(!state(&driver, id).finished);
    event(
        &mut driver,
        id,
        P::Mismatched(wire::pair_laptop_event::Mismatched {}),
    );
    answered(
        &mut driver,
        id,
        "pair.forget",
        wire::VaultCalled {
            response: wire::Response {
                kind: Some(wire::response::Kind::ForgetDestination(
                    wire::ForgetDestinationResponse {
                        forgotten: true,
                        revoked,
                        ..Default::default()
                    },
                )),
            }
            .encode_to_vec(),
            error: None,
        },
    );
    let after = state(&driver, id);
    assert_eq!(after.phase, Phase::Mismatch as i32);
    assert_eq!(after.title, "Not paired");
    assert_eq!(after.safety_number, "");
    assert_eq!(after.primary_label, "Try again");
    assert_eq!(after.secondary_label, "Cancel");
    assert!(!after.finished);
    assert_eq!(after.notice, notice);
    primary(&mut driver, id);
    assert_eq!(state(&driver, id).phase, Phase::Waiting as i32);
}
