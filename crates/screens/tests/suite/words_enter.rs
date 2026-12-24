//! `words.enter`: type the 24 words back (#1047 E1, R-1047-E3/E5). Ports
//! `WordsEntrySpec` (and the held-seed halves of `EnrollmentSpec`) headless: the
//! grid is judged by the core as it is typed, and a restore's answer arrives as
//! the worker thread's `OffThreadDone`, which these tests deliver by hand.

use crate::words_support;

use centraid_api_proto::core_v1 as wire;
use centraid_screens::custody::{routes, secrets};
use prost::Message;
use wire::word_entry::Mark;
use wire::words_enter_event::Kind as K;
use wire::words_enter_state::Phase;
use words_support::*;

const CODE: &str = r#"{"v":2,"gw":"gw-1"}"#;

fn open(route: wire::Route) -> Phone {
    let mut phone = phone(route, "ios");
    // The first screen of the runtime hears Appeared on start.
    phone.serve();
    phone
}

fn typed(phone: &mut Phone, position: u32, text: &str) {
    phone.send_enter(K::Typed(wire::WordsWordTyped {
        position,
        text: text.to_owned(),
    }));
}

fn code(phone: &mut Phone, text: &str) {
    phone.send_enter(K::Endpoint(wire::WordsEndpointTyped {
        text: text.to_owned(),
    }));
}

/// The primary control. A restore asks the owner check first; the member passes it.
fn primary(phone: &mut Phone) {
    phone.send_enter(K::Primary(wire::WordsPrimary {}));
    if phone
        .pending()
        .iter()
        .any(|k| matches!(k, wire::effect::Kind::OwnerCheck(c) if c.ask))
    {
        phone
            .driver
            .answer_effect(owner_checked(wire::owner_checked::Outcome::Succeeded));
        phone.serve();
    }
}

#[test]
fn a_restore_asks_the_owner_check_before_it_starts_and_only_a_pass_starts_it() {
    use wire::owner_checked::Outcome as C;
    let mut phone = filled(routes::restore(), Some(CODE));
    // The tap raises the check and nothing else: no restore has started.
    phone.send_enter(K::Primary(wire::WordsPrimary {}));
    assert!(matches!(
        phone.pending().as_slice(),
        [wire::effect::Kind::OwnerCheck(c)] if c.ask
    ));
    assert_eq!(phone.enter().phase, Phase::Entering as i32);
    // Dismissed: nothing starts, nothing is said, the words stay.
    phone.driver.answer_effect(owner_checked(C::Cancelled));
    phone.serve();
    assert_eq!(phone.enter().phase, Phase::Entering as i32);
    assert!(phone.enter().notice.is_empty());
    assert_eq!(phone.enter().cells[0].typed, "abandon");
    // Not recognised: a sentence, nothing starts.
    phone.send_enter(K::Primary(wire::WordsPrimary {}));
    phone.driver.answer_effect(owner_checked(C::Failed));
    phone.serve();
    assert_eq!(phone.enter().phase, Phase::Entering as i32);
    assert!(!phone.enter().notice.is_empty());
    // No passcode on a new phone: the restore goes ahead, with the warning shown.
    phone.send_enter(K::Primary(wire::WordsPrimary {}));
    phone.driver.answer_effect(owner_checked(C::Unavailable));
    phone.serve();
    assert_eq!(phone.enter().phase, Phase::Working as i32);
    assert!(phone.enter().notice.contains("no passcode"));
}

#[test]
fn a_running_restore_lists_the_key_records_previews_and_photos_with_the_records_progress() {
    use wire::owner_checked::Outcome as C;
    let mut phone = filled(routes::restore(), Some(CODE));
    phone.send_enter(K::Primary(wire::WordsPrimary {}));
    phone.driver.answer_effect(owner_checked(C::Unavailable));
    phone.serve();
    let before = phone.enter();
    assert_eq!(before.title, "Restore your vault");
    assert!(before.steps.is_empty(), "the key is still being checked");
    assert!(!before.progress.is_empty(), "the lookup is still said");
    phone.send_enter(K::RestoreBytes(wire::WordsRestoreBytes {
        done: 38_000_000,
        total: 120_000_000,
    }));
    phone.serve();
    let shown = phone.enter();
    assert_eq!(shown.title, "Bringing your vault back");
    assert_eq!(shown.body, "Keep the app open.");
    assert_eq!(
        shown.footer,
        "Your vault opens when your records are back. Photos come after."
    );
    assert_eq!(
        shown
            .courtyard
            .as_ref()
            .map(|mark| (mark.lit, mark.coming, mark.half)),
        Some((1, 2, 0)),
        "the recovery key is in, the records are coming back"
    );
    assert!(shown.progress.is_empty(), "the list says it from here");
    let steps: Vec<(&str, &str, &str, &str, bool, bool)> = shown
        .steps
        .iter()
        .map(|step| {
            (
                step.title.as_str(),
                step.detail.as_str(),
                step.badge.as_str(),
                step.icon.as_str(),
                step.active,
                step.bar,
            )
        })
        .collect();
    assert_eq!(
        steps,
        [
            ("Recovery key", "", "Opened", "Key", false, false),
            (
                "Records",
                "38 of 120 MB",
                "Restoring",
                "FileText",
                true,
                true
            ),
            (
                "Photo previews",
                "Small versions, for browsing.",
                "Next",
                "Grid",
                false,
                false
            ),
            (
                "Photos and files",
                "Newest first, in the background.",
                "Then",
                "Image",
                false,
                false
            ),
        ]
    );
    assert_eq!(shown.steps[1].milli, 316);
    let rooms: Vec<(u32, u32, u32)> = shown
        .steps
        .iter()
        .map(|step| {
            let room = step.room.as_ref().expect("every stage is a room's bar");
            assert!(room.bar, "a step's room is a bar");
            (room.lit, room.coming, room.room)
        })
        .collect();
    assert_eq!(
        rooms,
        [(1, 0, 1), (0, 2, 2), (0, 0, 4), (0, 0, 8)],
        "the key is done, the records are the room coming, the rest are neutral"
    );
}

#[test]
fn no_step_list_is_drawn_before_or_after_the_restore_runs() {
    let phone = filled(routes::restore(), Some(CODE));
    assert!(phone.enter().steps.is_empty());
}

fn valid_words() -> String {
    words_a().join(" ")
}

/// All 24 cells typed at once (a space moves to the next cell), the pairing
/// code pasted first for a restore.
fn filled(route: wire::Route, pasted: Option<&str>) -> Phone {
    let mut phone = open(route);
    if let Some(text) = pasted {
        code(&mut phone, text);
    }
    typed(&mut phone, 1, &valid_words());
    phone
}

fn restore_answer(vaults: &[(&str, u32, i64, &str)], unclaimed: &[u32]) -> wire::OffThreadDone {
    let response = wire::Response {
        kind: Some(wire::response::Kind::Restore(wire::RestoreResponse {
            credentials_to_store: Vec::new(),
            device: String::new(),
            vaults: vaults
                .iter()
                .map(|(path, index, rows, safety)| wire::RestoredVault {
                    vault_id: format!("id-{index}"),
                    index: *index,
                    path: (*path).to_owned(),
                    rows: *rows,
                    safety_number: (*safety).to_owned(),
                    ..wire::RestoredVault::default()
                })
                .collect(),
            gap_scanned: 0,
            unclaimed: unclaimed
                .iter()
                .map(|index| wire::UnclaimedVault {
                    index: *index,
                    vault_id: "ab".repeat(32),
                    reason: "logs only".to_owned(),
                    claimed: false,
                    newer_here: false,
                })
                .collect(),
            older_offers: Vec::new(),
            tokens: Vec::new(),
            unproven_newest: Vec::new(),
            unsent_local: Vec::new(),
            vault_here: None,
        })),
    };
    wire::OffThreadDone {
        tag: "restore".to_owned(),
        bytes: wire::VaultCalled {
            response: response.encode_to_vec(),
            error: None,
        }
        .encode_to_vec(),
    }
}

fn restore_offer(newest_ms: i64, offered_ms: i64) -> wire::OffThreadDone {
    let response = wire::Response {
        kind: Some(wire::response::Kind::Restore(wire::RestoreResponse {
            credentials_to_store: Vec::new(),
            device: String::new(),
            vaults: Vec::new(),
            gap_scanned: 0,
            unclaimed: Vec::new(),
            older_offers: vec![wire::OlderOffer {
                consent: Some(wire::RestoreConsent {
                    index: 0,
                    vault_id: "ab".repeat(32),
                    newest_root: vec![1; 32],
                    selected_root: vec![2; 32],
                }),
                index: 0,
                vault_id: "ab".repeat(32),
                newest_taken_at_ms: newest_ms,
                offered_taken_at_ms: offered_ms,
                device: "Office Mac".to_owned(),
            }],
            tokens: Vec::new(),
            unproven_newest: Vec::new(),
            unsent_local: Vec::new(),
            vault_here: None,
        })),
    };
    wire::OffThreadDone {
        tag: "restore".to_owned(),
        bytes: wire::VaultCalled {
            response: response.encode_to_vec(),
            error: None,
        }
        .encode_to_vec(),
    }
}

/// A restore that cannot prove the newest backup it found is the newest: nothing claimed.
fn restore_unproven(taken_ms: i64) -> wire::OffThreadDone {
    let response = wire::Response {
        kind: Some(wire::response::Kind::Restore(wire::RestoreResponse {
            unproven_newest: vec![wire::UnprovenNewest {
                consent: Some(wire::RestoreConsent {
                    index: 0,
                    vault_id: "ab".repeat(32),
                    newest_root: vec![1; 32],
                    selected_root: vec![2; 32],
                }),
                index: 0,
                vault_id: "ab".repeat(32),
                taken_at_ms: taken_ms,
                label: "Office Mac".to_owned(),
                bytes: 1_240_000_000,
                ..Default::default()
            }],
            ..wire::RestoreResponse::default()
        })),
    };
    wire::OffThreadDone {
        tag: "restore".to_owned(),
        bytes: wire::VaultCalled {
            response: response.encode_to_vec(),
            error: None,
        }
        .encode_to_vec(),
    }
}

/// A restore whose claim LANDED but whose vault could not be kept on this phone: nothing was
/// restored, the old phone is already stopped.
fn restore_claimed_unfinished() -> wire::OffThreadDone {
    restore_claimed_unfinished_on("")
}

fn nothing_held_on(device: &str) -> wire::OffThreadDone {
    let response = wire::Response {
        kind: Some(wire::response::Kind::Restore(wire::RestoreResponse {
            device: device.to_owned(),
            gap_scanned: 1,
            ..wire::RestoreResponse::default()
        })),
    };
    wire::OffThreadDone {
        tag: "restore".to_owned(),
        bytes: wire::VaultCalled {
            response: response.encode_to_vec(),
            error: None,
        }
        .encode_to_vec(),
    }
}

fn restore_claimed_unfinished_on(device: &str) -> wire::OffThreadDone {
    let response = wire::Response {
        kind: Some(wire::response::Kind::Restore(wire::RestoreResponse {
            unclaimed: vec![wire::UnclaimedVault {
                index: 0,
                vault_id: "ab".repeat(32),
                reason: "logs only".to_owned(),
                claimed: true,
                newer_here: false,
            }],
            device: device.to_owned(),
            ..wire::RestoreResponse::default()
        })),
    };
    wire::OffThreadDone {
        tag: "restore".to_owned(),
        bytes: wire::VaultCalled {
            response: response.encode_to_vec(),
            error: None,
        }
        .encode_to_vec(),
    }
}

fn restore_refused(code: wire::ErrorCode) -> wire::OffThreadDone {
    wire::OffThreadDone {
        tag: "restore".to_owned(),
        bytes: wire::VaultCalled {
            response: Vec::new(),
            error: Some(wire::Error {
                code: code as i32,
                detail: "logs only".to_owned(),
                ..wire::Error::default()
            }),
        }
        .encode_to_vec(),
    }
}

fn deliver(phone: &mut Phone, done: wire::OffThreadDone) {
    phone
        .driver
        .send(phone.id, wire::screen_event::Kind::OffThreadDone(done));
    phone.serve();
}

#[test]
fn the_grid_opens_empty_and_secure_with_the_pairing_codes_field_only_for_a_restore() {
    let phone = open(routes::restore());
    let state = phone.enter();
    assert_eq!(state.phase, Phase::Entering as i32);
    assert!(state.secure);
    assert_eq!(state.cells.len(), 24);
    assert!(state.cells.iter().all(|c| c.mark == Mark::Empty as i32));
    assert_eq!(state.cells[4].accessibility_label, "Word 5");
    assert_eq!(state.title, "Restore with your recovery key");
    assert!(
        state
            .endpoint_label
            .starts_with("Type the code your computer shows.")
    );
    assert_eq!(state.code_slots, 8, "the boxes pairing has");
    assert_eq!(state.endpoint_placeholder, "Pairing code");
    assert!(!state.primary_enabled);

    let rekey = open(routes::rekey_for_locker());
    let state = rekey.enter();
    assert_eq!(state.title, "Enter your recovery key");
    assert_eq!(state.endpoint_label, "");
    assert_eq!(state.primary_label, "Use this key");
}

#[test]
fn the_pairing_code_is_scanned_as_well_as_pasted_wherever_its_field_is_drawn() {
    let mut with_camera = open(routes::restore());
    with_camera.send_enter(K::Capability(wire::WordsScanCapability { camera: true }));
    let state = with_camera.enter();
    assert_eq!(state.scan_label, "Scan a QR code instead");
    assert!(state.scan_camera);
    assert_eq!(state.photo_label, "Choose a photo");

    // NO CAMERA: the same control opens the photo picker.
    let no_camera = open(routes::restore());
    assert_eq!(no_camera.enter().scan_label, "Scan a QR code instead");
    assert!(!no_camera.enter().scan_camera);
    assert_eq!(no_camera.enter().photo_label, "");

    // A re-key names no gateway, so there is nothing to scan.
    let mut rekey = open(routes::rekey_for_locker());
    rekey.send_enter(K::Capability(wire::WordsScanCapability { camera: true }));
    assert_eq!(rekey.enter().scan_label, "");

    // A scan stands in for the boxes and waits for the primary; typing a code brings them back.
    with_camera.send_enter(K::Unread(wire::WordsPhotoUnread {}));
    assert!(
        with_camera
            .enter()
            .notice
            .starts_with("No readable QR code in that photo.")
    );
    with_camera.send_enter(K::Scanned(wire::WordsScanned {
        payload: NAMED_CODE.to_owned(),
    }));
    let state = with_camera.enter();
    assert_eq!((state.endpoint.as_str(), state.code_slots), ("", 0));
    assert_eq!(state.scanned_label, "Code scanned");
    assert_eq!(state.scanned_device, "Studio Mac mini");
    assert_eq!(state.notice, "");
    assert_eq!(state.phase, Phase::Entering as i32);
    code(&mut with_camera, "7f3kq9md");
    let state = with_camera.enter();
    assert_eq!(
        (state.endpoint.as_str(), state.code_slots),
        ("7F3K-Q9MD", 8)
    );
    assert_eq!(state.scanned_label, "");
}

#[test]
fn typing_asks_the_core_and_a_space_runs_on_into_the_next_cells() {
    let mut phone = open(routes::restore());
    typed(&mut phone, 3, "abandon ability ");
    let state = phone.enter();
    assert_eq!(state.cells[2].typed, "abandon");
    assert_eq!(state.cells[3].typed, "ability");
    assert_eq!(state.cells[4].typed, "");
    assert_eq!(state.cells[2].mark, Mark::Known as i32);
    // A suggestion picked fills its cell.
    phone.send_enter(K::Picked(wire::WordsSuggestionPicked {
        position: 1,
        word: "zoo".to_owned(),
    }));
    assert_eq!(phone.enter().cells[0].typed, "zoo");
}

#[test]
fn the_verdict_speaks_in_order_the_count_an_unknown_word_by_place_then_the_checksum() {
    let mut phone = open(routes::restore());
    typed(&mut phone, 1, "abandon ability");
    assert_eq!(
        phone.enter().notice,
        "Your recovery key is 24 words. There are 2 here."
    );
    let mut one = open(routes::restore());
    typed(&mut one, 1, "abandon");
    assert_eq!(
        one.enter().notice,
        "Your recovery key is 24 words. There is 1 here."
    );

    let mut half = open(routes::restore());
    typed(&mut half, 1, "abandon aband mirrow");
    let marks: Vec<i32> = half.enter().cells.iter().take(3).map(|c| c.mark).collect();
    assert_eq!(
        marks,
        [Mark::Known, Mark::Typing, Mark::Unknown].map(|mark| mark as i32),
        "only a word that cannot become a list word is marked wrong while typing"
    );

    let mut unknown = open(routes::restore());
    let mut words = vec!["abandon"; 24];
    words[4] = "aband";
    typed(&mut unknown, 1, &words.join(" "));
    let state = unknown.enter();
    assert_eq!(
        state.notice,
        "Word 5 isn’t a recovery key word. Check the spelling."
    );
    assert_eq!(state.wrong_position, 5, "the keyboard goes back to it");
    assert_eq!(state.cells[4].mark, Mark::Unknown as i32);
    assert!(state.cells[4].suggestions.contains(&"abandon".to_owned()));
    assert_eq!(state.cells[0].mark, Mark::Known as i32);
    assert!(!state.primary_enabled);

    // THE LAST WORD IS NOT WRONG WHILE IT CAN STILL GROW; sent again as it stands, it is judged.
    let mut last = open(routes::restore());
    let mut words = vec!["abandon"; 24];
    words[23] = "aband";
    typed(&mut last, 1, &words.join(" "));
    assert_eq!(last.enter().notice, "");
    assert_eq!(last.enter().cells[23].mark, Mark::Typing as i32);
    assert_eq!(last.enter().wrong_position, 0);
    typed(&mut last, 24, "aband");
    assert_eq!(
        last.enter().notice,
        "Word 24 isn’t a recovery key word. Check the spelling."
    );
    assert_eq!(last.enter().wrong_position, 24);

    let mut bad = open(routes::restore());
    typed(&mut bad, 1, &vec!["abandon"; 24].join(" "));
    assert_eq!(
        bad.enter().notice,
        "Those words don’t match. Check the order and spelling."
    );

    let mut many = open(routes::restore());
    typed(&mut many, 1, &vec!["abandon"; 25].join(" "));
    // The 25th word has nowhere to land; the grid holds 24.
    assert_eq!(many.enter().cells.len(), 24);
}

#[test]
fn a_restore_waits_for_its_gateways_pairing_code_valid_words_alone_leave_the_control_closed() {
    let mut phone = filled(routes::restore(), None);
    assert!(
        phone
            .enter()
            .endpoint_label
            .starts_with("Type the code your computer shows.")
    );
    assert!(!phone.enter().primary_enabled);
    // A STRAY TAP ASKS NOTHING.
    primary(&mut phone);
    assert_eq!(phone.enter().phase, Phase::Entering as i32);
    code(&mut phone, "   ");
    assert!(!phone.enter().primary_enabled, "blank is no code");
    code(&mut phone, "7F3K-Q9M");
    assert!(
        !phone.enter().primary_enabled,
        "seven characters are not one"
    );
    code(&mut phone, CODE);
    assert!(phone.enter().primary_enabled);
}

#[test]
fn a_valid_phrase_opens_the_one_control_and_a_restore_answer_drops_every_word() {
    let mut phone = filled(routes::restore(), Some(CODE));
    assert!(phone.enter().primary_enabled);
    primary(&mut phone);
    let state = phone.enter();
    assert_eq!(state.phase, Phase::Working as i32);
    assert_eq!(
        state.progress,
        "Looking for your computer and checking what it holds. This can take a minute."
    );
    deliver(
        &mut phone,
        restore_answer(&[("/v/a/vault.db", 0, 1_204, "12345 67890")], &[]),
    );
    // A RESTORE ENDS THE SCREEN: the core brings the restored vault to the front
    // and closes every screen, so there is no page of results to draw.
    let state = phone.enter();
    assert!(state.finished);
    assert!(!state.secure && state.cells.is_empty());
    assert_eq!(state.endpoint, "");
    // The seed was stored and the words kept for Settings.
    assert!(phone.shell.device.contains_key(secrets::LOCAL_WORDS));
    assert_eq!(phone.keeper.log(), vec!["adopt [0] seed=true".to_owned()]);
}

#[test]
fn a_restore_with_previews_still_on_the_backup_device_finishes_and_keeps_the_vault() {
    let mut phone = filled(routes::restore(), Some(CODE));
    primary(&mut phone);
    let response = wire::Response {
        kind: Some(wire::response::Kind::Restore(wire::RestoreResponse {
            vaults: vec![wire::RestoredVault {
                vault_id: "id-0".to_owned(),
                index: 0,
                path: "/v/a/vault.db".to_owned(),
                rows: 10,
                safety_number: "12345 67890".to_owned(),
                derivatives_landed: 3,
                derivatives_total: 12,
            }],
            ..wire::RestoreResponse::default()
        })),
    };
    deliver(
        &mut phone,
        wire::OffThreadDone {
            tag: "restore".to_owned(),
            bytes: wire::VaultCalled {
                response: response.encode_to_vec(),
                error: None,
            }
            .encode_to_vec(),
        },
    );
    assert!(phone.enter().finished);
    assert_eq!(phone.keeper.log(), vec!["adopt [0] seed=true".to_owned()]);
    assert!(phone.shell.device.contains_key(secrets::LOCAL_WORDS));
    assert!(phone.enter().cells.is_empty());
}

#[test]
fn an_unreachable_gateway_or_an_empty_one_keeps_the_words_on_screen_with_the_sentence() {
    let cases = [
        (
            restore_refused(wire::ErrorCode::PeerUnreachable),
            "Your computer didn’t answer. Check it’s on and connected, then try again.",
        ),
        (
            nothing_held_on("Office Mac"),
            "Office Mac has no backup for that recovery key. Check it’s the right one.",
        ),
        // NOTHING ANSWERED TO THE CODE: wrong or offline, in the words pairing uses.
        (
            restore_refused(wire::ErrorCode::PairingCodeNotFound),
            "Couldn’t find a computer with that code. Type the one it shows now, and check this phone and the computer are both online.",
        ),
        (
            restore_refused(wire::ErrorCode::PairingCodeExpired),
            "That code didn’t work. Type the one your computer shows now.",
        ),
        (
            restore_refused(wire::ErrorCode::Unauthorized),
            "Your computer didn’t accept the restore. Check it’s the computer you paired, then try again.",
        ),
        // A BACKUP THIS PHONE WOULD NOT ACCEPT says so, never "could not reach".
        (
            restore_refused(wire::ErrorCode::Internal),
            "The restored copy didn’t pass its check, so nothing changed. Try again.",
        ),
    ];
    for (done, sentence) in cases {
        let mut phone = filled(routes::restore(), Some(CODE));
        primary(&mut phone);
        deliver(&mut phone, done);
        let state = phone.enter();
        assert_eq!(state.phase, Phase::Entering as i32);
        assert_eq!(state.notice, sentence);
        assert_eq!(state.cells[0].typed, "abandon", "the words stay");
        assert!(!phone.shell.device.contains_key(secrets::LOCAL_SEED));
        assert!(phone.shell.synced.is_empty());
    }
}

/// **#1188, B5.** A newest backup that will not open and an older one that does is OFFERED: the
/// screen says which, claims nothing, stores nothing, and either restores the older one on a yes
/// or goes back to the scan step for a different backup device.
#[test]
fn an_older_backup_is_offered_and_taken_only_on_a_yes() {
    // Tuesday 10 November 2026, 21:40 UTC, and four days before it.
    let newest = 1_794_346_800_000_i64;
    let older = newest - 4 * 86_400_000;
    let mut phone = filled(routes::restore(), Some(CODE));
    primary(&mut phone);
    deliver(&mut phone, restore_offer(newest, older));
    let state = phone.enter();
    assert_eq!(state.phase, Phase::Offer as i32);
    assert_eq!(state.title, "Newest backup won’t open");
    assert!(state.body.contains("4 days older"), "{}", state.body);
    assert!(
        state.body.starts_with("Office Mac has one from "),
        "{}",
        state.body
    );
    assert!(!state.body.contains("newer one"), "{}", state.body);
    assert!(
        state.primary_label.starts_with("Restore "),
        "{}",
        state.primary_label
    );
    assert!(state.primary_enabled);
    assert_eq!(state.another_label, "Type another code");
    assert_eq!(state.offer_rows.len(), 2);
    assert!(!state.offer_rows[0].opens && state.offer_rows[1].opens);
    assert_eq!(state.offer_rows[0].title, "Office Mac");
    assert!(state.cells.is_empty() && !state.secure, "no word is drawn");
    // NOTHING WAS STORED OR CLAIMED.
    assert!(!phone.shell.device.contains_key(secrets::LOCAL_SEED));
    assert!(phone.keeper.log().is_empty());

    // A DIFFERENT BACKUP DEVICE: back to the scan step, the code field empty, the words kept.
    phone.send_enter(K::Another(wire::WordsAnother {}));
    let state = phone.enter();
    assert_eq!(state.phase, Phase::Entering as i32);
    assert_eq!(state.endpoint, "");
    assert!(state.offer_rows.is_empty());
    assert_eq!(state.cells[0].typed, "abandon");

    // A YES: the restore is sent again, asking for the older backup.
    let mut phone = filled(routes::restore(), Some(CODE));
    primary(&mut phone);
    deliver(&mut phone, restore_offer(newest, older));
    phone.send_enter(K::Primary(wire::WordsPrimary {}));
    assert_eq!(phone.enter().phase, Phase::Working as i32);
}

/// **#1191, E8.** A restore that cannot prove it holds the newest backup ASKS before it claims:
/// the sentence names the date and the backup, claims nothing and says nothing is verified; a
/// yes sends the restore again.
#[test]
fn a_restore_that_cannot_prove_the_newest_asks_before_it_claims() {
    let taken = 1_794_346_800_000_i64;
    let mut phone = filled(routes::restore(), Some(CODE));
    primary(&mut phone);
    deliver(&mut phone, restore_unproven(taken));
    let state = phone.enter();
    assert_eq!(state.phase, Phase::Offer as i32);
    assert_eq!(state.title, "Restore this backup?");
    assert_eq!(state.body, "This is the newest backup on Office Mac.");
    assert_eq!(state.primary_label, "Restore this one");
    assert!(state.primary_enabled);
    assert_eq!(state.offer_rows.len(), 1);
    assert_eq!(state.offer_rows[0].icon, "Clock");
    assert_eq!(state.offer_rows[0].title, "10 Nov 2026 · 21:40");
    assert_eq!(state.offer_rows[0].detail, "1.2 GB");
    for word in ["verified", "latest", "newest backup is"] {
        assert!(!state.body.contains(word), "{word}: {}", state.body);
    }
    assert!(!phone.shell.device.contains_key(secrets::LOCAL_SEED));
    assert!(phone.keeper.log().is_empty());

    phone.send_enter(K::Primary(wire::WordsPrimary {}));
    let state = phone.enter();
    assert_eq!(state.phase, Phase::Working as i32);
    assert_eq!(
        state.title, "Bringing your vault back",
        "no second look for it"
    );
    assert_eq!(state.progress, "");
    assert_eq!(state.steps.len(), 4);
}

fn restore_unsent(items: Option<u64>) -> wire::OffThreadDone {
    let response = wire::Response {
        kind: Some(wire::response::Kind::Restore(wire::RestoreResponse {
            unsent_local: vec![wire::UnsentLocal {
                index: 0,
                vault_id: "ab".repeat(32),
                items,
                taken_at_ms: 1_794_346_800_000,
                consent: Some(wire::UnsentConsent {
                    index: 0,
                    vault_id: "ab".repeat(32),
                    incoming_root: vec![1; 32],
                    local_writes: 7,
                }),
            }],
            ..wire::RestoreResponse::default()
        })),
    };
    wire::OffThreadDone {
        tag: "restore".to_owned(),
        bytes: wire::VaultCalled {
            response: response.encode_to_vec(),
            error: None,
        }
        .encode_to_vec(),
    }
}

fn restore_met(
    here: wire::VaultHere,
    found: Option<i64>,
    elsewhere: Vec<wire::BackupElsewhere>,
) -> wire::OffThreadDone {
    let response = wire::Response {
        kind: Some(wire::response::Kind::Restore(wire::RestoreResponse {
            unproven_newest: found
                .map(|taken_at_ms| wire::UnprovenNewest {
                    consent: Some(wire::RestoreConsent {
                        index: 0,
                        vault_id: "ab".repeat(32),
                        newest_root: vec![1; 32],
                        selected_root: vec![2; 32],
                    }),
                    vault_id: "ab".repeat(32),
                    taken_at_ms,
                    label: "Office Mac".to_owned(),
                    bytes: 1_240_000_000,
                    elsewhere,
                    ..Default::default()
                })
                .into_iter()
                .collect(),
            vault_here: Some(here),
            ..wire::RestoreResponse::default()
        })),
    };
    wire::OffThreadDone {
        tag: "restore".to_owned(),
        bytes: wire::VaultCalled {
            response: response.encode_to_vec(),
            error: None,
        }
        .encode_to_vec(),
    }
}

fn vault_here(stop: wire::vault_here::Stop) -> wire::VaultHere {
    let held = |kind: &str, count| wire::HeldCount {
        kind: kind.to_owned(),
        count,
    };
    wire::VaultHere {
        vault_id: "here".to_owned(),
        held: vec![held("photo", 47), held("note", 12), held("locker_item", 3)],
        device: "Office Mac".to_owned(),
        stop: stop as i32,
        ..Default::default()
    }
}

/// **#1301, board RestoreDifferent.**
#[test]
fn a_backup_of_a_different_vault_asks_once_and_says_what_leaves_this_phone() {
    use wire::vault_here::Stop;
    let mut phone = filled(routes::restore(), Some(CODE));
    primary(&mut phone);
    deliver(
        &mut phone,
        restore_met(
            vault_here(Stop::Unspecified),
            Some(1_794_346_800_000),
            Vec::new(),
        ),
    );
    let state = phone.enter().clone();
    assert_eq!(state.phase, Phase::Offer as i32);
    assert_eq!(state.title, "Replace the vault on this phone?");
    assert_eq!(
        state.body,
        "This backup is a different vault. The one on this phone is removed, its backup stays on \
         Office Mac, and its own recovery key brings it back."
    );
    assert_eq!(
        state.footer, "On this phone: 47 photos, 12 notes",
        "Locker is not spoken of"
    );
    assert_eq!(state.offer_rows.len(), 1);
    assert_eq!(state.offer_rows[0].detail, "1.2 GB");
    assert_eq!(state.primary_label, "Replace and restore");
    assert!(state.primary_enabled && !state.primary_destructive);
    assert_eq!(state.secondary_label, "Cancel");
    assert!(state.another_label.is_empty());

    // THE YES GOES ON to the restore, with no second question.
    let mut agreed = filled(routes::restore(), Some(CODE));
    primary(&mut agreed);
    deliver(
        &mut agreed,
        restore_met(
            wire::VaultHere {
                name: "Home".to_owned(),
                ..vault_here(Stop::Unspecified)
            },
            Some(1_794_346_800_000),
            vec![wire::BackupElsewhere {
                name: "Desk".to_owned(),
                newer_ms: 0,
            }],
        ),
    );
    assert_eq!(agreed.enter().footer, "On this phone: Home");
    assert!(
        agreed
            .enter()
            .body
            .ends_with("Desk didn’t answer, and may have a newer one."),
        "{}",
        agreed.enter().body
    );
    agreed.send_enter(K::Primary(wire::WordsPrimary {}));
    assert_eq!(agreed.enter().phase, Phase::Working as i32);
    assert_eq!(agreed.enter().title, "Bringing your vault back");

    // CANCEL CHANGES NOTHING.
    phone.send_enter(K::Secondary(wire::WordsSecondary {}));
    assert!(phone.enter().finished);
    assert!(!phone.shell.device.contains_key(secrets::LOCAL_SEED));
    assert!(phone.keeper.log().is_empty());
}

#[test]
fn an_older_backup_of_a_different_vault_is_agreed_to_before_the_vault_here_is() {
    let mut phone = filled(routes::restore(), Some(CODE));
    primary(&mut phone);
    deliver(
        &mut phone,
        restore_offer(1_794_346_800_000, 1_794_260_400_000),
    );
    assert_eq!(phone.enter().title, "Newest backup won’t open");
    phone.send_enter(K::Primary(wire::WordsPrimary {}));
    deliver(
        &mut phone,
        restore_met(
            vault_here(wire::vault_here::Stop::Unspecified),
            None,
            Vec::new(),
        ),
    );
    let state = phone.enter();
    assert_eq!(state.title, "Replace the vault on this phone?");
    assert_eq!(state.offer_rows.len(), 1, "the older backup's own day");
    assert!(state.offer_rows[0].detail.is_empty());
}

/// **#1301, boards RestoreDifferentUnsent and RestoreDifferentKey.** Each stop says what to do
/// first, opens it, and lets nothing past: no other key, and what was typed is gone.
#[test]
fn a_vault_here_that_may_not_go_stops_the_restore_and_opens_what_comes_first() {
    use wire::vault_here::Stop;
    let unsent = |items| wire::VaultHere {
        items,
        ..vault_here(Stop::Unsent)
    };
    let first = "Back up this phone first";
    let cases = [
        (
            unsent(Some(3)),
            first,
            "3 items on this phone aren’t backed up yet. Back them up, then start the restore again.",
            "Back up now",
            "backup.home",
        ),
        (
            unsent(Some(1)),
            first,
            "1 item on this phone isn’t backed up yet. Back it up, then start the restore again.",
            "Back up now",
            "backup.home",
        ),
        (
            unsent(None),
            first,
            "Some changes on this phone aren’t backed up yet. Back them up, then start the restore again.",
            "Back up now",
            "backup.home",
        ),
        (
            wire::VaultHere {
                left_out: true,
                ..unsent(Some(2))
            },
            first,
            "2 videos are left out of this phone’s backup. Turn on Include videos in Backup, then start the restore again.",
            "Open Backup",
            "backup.home",
        ),
        (
            wire::VaultHere {
                read_only: true,
                ..unsent(Some(2))
            },
            first,
            "This vault moved to another phone before some changes here were backed up. Decide about them in Backup, then start the restore again.",
            "Open Backup",
            "backup.home",
        ),
        (
            vault_here(Stop::NoBackup),
            first,
            "The vault on this phone has no backup. Set one up, then start the restore again.",
            "Set up backup",
            "pair.laptop",
        ),
        (
            vault_here(Stop::KeyNotSaved),
            "Save your recovery key first",
            "The recovery key of the vault on this phone was never saved. Without it, that vault’s backup can’t be opened again.",
            "Show recovery key",
            "words.show",
        ),
    ];
    for (here, title, body, action, opens) in cases {
        let mut phone = filled(routes::restore(), Some(CODE));
        primary(&mut phone);
        deliver(&mut phone, restore_met(here, None, Vec::new()));
        let state = phone.enter().clone();
        assert_eq!(
            (state.title.as_str(), state.body.as_str()),
            (title, body),
            "{action}"
        );
        assert_eq!(state.primary_label, action);
        assert!(state.primary_enabled && !state.primary_destructive);
        assert_eq!(state.secondary_label, "Cancel");
        assert!(state.another_label.is_empty() && state.footer.is_empty());
        assert!(state.offer_rows.is_empty() && state.cells.is_empty());

        phone.send_enter(K::Another(wire::WordsAnother {}));
        assert_eq!(phone.enter().title, title, "nothing gets past it");

        phone.send_enter(K::Primary(wire::WordsPrimary {}));
        assert!(phone.enter().finished);
        let opened: Vec<String> = phone
            .pending()
            .into_iter()
            .filter_map(|effect| match effect {
                wire::effect::Kind::OpenRoute(open) => open.route.map(|route| route.screen),
                _ => None,
            })
            .collect();
        assert_eq!(opened, [opens]);
        assert!(!phone.shell.device.contains_key(secrets::LOCAL_SEED));
        assert!(phone.keeper.log().is_empty());
    }
}

/// **#1301, board RestoreUnsent.** A restore that would replace changes no backup holds stops
/// with their true count, or "Some changes" when the core could not count; Replace anyway is the
/// only way on, and Cancel changes nothing.
#[test]
fn a_restore_that_would_replace_unsent_changes_stops_and_says_how_many() {
    let mut phone = filled(routes::restore(), Some(CODE));
    primary(&mut phone);
    deliver(&mut phone, restore_unsent(Some(3)));
    let state = phone.enter();
    assert_eq!(state.phase, Phase::Offer as i32);
    assert_eq!(state.title, "Changes here aren’t backed up");
    assert_eq!(
        state.body,
        "3 items on this phone have changes that never reached your backup device. If you replace this phone’s copy, those changes are gone for good."
    );
    assert_eq!(state.primary_label, "Replace anyway");
    assert!(state.primary_destructive && state.primary_enabled);
    assert_eq!(state.secondary_label, "Cancel");
    assert!(state.another_label.is_empty());
    assert_eq!(state.offer_rows.len(), 1);
    assert_eq!(state.offer_rows[0].title, "Your computer");
    assert!(
        state.offer_rows[0]
            .detail
            .ends_with("doesn’t include them."),
        "{}",
        state.offer_rows[0].detail
    );
    assert!(!phone.shell.device.contains_key(secrets::LOCAL_SEED));

    let mut one = filled(routes::restore(), Some(CODE));
    primary(&mut one);
    deliver(&mut one, restore_unsent(Some(1)));
    assert!(
        one.enter()
            .body
            .starts_with("1 item on this phone has changes")
    );

    let mut unknown = filled(routes::restore(), Some(CODE));
    primary(&mut unknown);
    deliver(&mut unknown, restore_unsent(None));
    let body = unknown.enter().body.clone();
    assert!(
        body.starts_with("Some changes on this phone never reached"),
        "{body}"
    );
    assert!(!body.chars().any(|c| c.is_ascii_digit()), "{body}");

    // CANCEL CHANGES NOTHING: the screen closes, nothing was stored or claimed.
    phone.send_enter(K::Secondary(wire::WordsSecondary {}));
    assert!(phone.enter().finished);
    assert!(!phone.shell.device.contains_key(secrets::LOCAL_SEED));
    assert!(phone.keeper.log().is_empty());
}

/// **#1301.** Replace anyway starts the restore; a failure after the claim says so truthfully and
/// Restore again starts from the words, with no permission held over.
#[test]
fn replace_anyway_restores_and_a_failure_afterwards_never_keeps_the_permission() {
    let mut phone = filled(routes::restore(), Some(CODE));
    primary(&mut phone);
    deliver(&mut phone, restore_unsent(Some(3)));
    phone.send_enter(K::Primary(wire::WordsPrimary {}));
    assert_eq!(phone.enter().phase, Phase::Working as i32);

    let unfinished = {
        let response = wire::Response {
            kind: Some(wire::response::Kind::Restore(wire::RestoreResponse {
                unclaimed: vec![wire::UnclaimedVault {
                    index: 0,
                    vault_id: "ab".repeat(32),
                    reason: String::new(),
                    claimed: true,
                    newer_here: false,
                }],
                ..wire::RestoreResponse::default()
            })),
        };
        wire::OffThreadDone {
            tag: "restore".to_owned(),
            bytes: wire::VaultCalled {
                response: response.encode_to_vec(),
                error: None,
            }
            .encode_to_vec(),
        }
    };
    deliver(&mut phone, unfinished);
    let state = phone.enter();
    assert_eq!(state.phase, Phase::Stopped as i32);
    assert_eq!(
        state.body,
        "Your old phone has stopped, but this phone couldn’t finish restoring. Restore again to finish."
    );
    assert!(!state.primary_destructive);

    phone.send_enter(K::Another(wire::WordsAnother {}));
    assert_eq!(phone.enter().phase, Phase::Entering as i32);
    code(&mut phone, CODE);
    primary(&mut phone);
    assert_eq!(phone.enter().phase, Phase::Working as i32);
    deliver(&mut phone, restore_unsent(Some(3)));
    let state = phone.enter();
    assert_eq!(state.phase, Phase::Offer as i32, "a retry is asked again");
    assert_eq!(state.primary_label, "Replace anyway");
}

#[test]
fn re_keying_done_says_the_words_are_back_and_nothing_to_key_offers_the_restore_with_the_words_kept()
 {
    let mut phone = filled(routes::rekey_for_locker(), None);
    phone.keeper.set_indexed(1);
    assert!(phone.enter().primary_enabled);
    primary(&mut phone);
    let state = phone.enter();
    assert_eq!(state.title, "Recovery key restored");
    assert!(state.cells.is_empty());
    assert_eq!(
        state.body,
        "Locker and backups open again for the vault made with this key."
    );
    assert_eq!(phone.keeper.log(), vec!["rekey seed=true".to_owned()]);

    let mut none = filled(routes::rekey_for_locker(), None);
    primary(&mut none);
    let state = none.enter();
    assert_eq!(state.phase, Phase::Entering as i32);
    assert!(
        state
            .notice
            .starts_with("No vault on this phone uses this key.")
    );
    assert_eq!(state.primary_label, "Restore my vault");
    // THE OFFERED RESTORE DRAWS THE CODE'S FIELD AND WAITS FOR IT (#1080 A23).
    assert!(
        state
            .endpoint_label
            .starts_with("Type the code your computer shows.")
    );
    assert!(!state.primary_enabled);
    assert_eq!(state.cells[0].typed, "abandon");
    code(&mut none, CODE);
    assert!(none.enter().primary_enabled);
    primary(&mut none);
    assert_eq!(none.enter().phase, Phase::Working as i32);
}

#[test]
fn a_re_key_explains_itself_in_its_doors_words_pairings_lockers_and_a_restores_own() {
    let pairing = open(routes::rekey_for_pairing());
    assert_eq!(
        pairing.enter().origin,
        wire::WordsEnterOrigin::Pairing as i32
    );
    assert_eq!(
        pairing.enter().body,
        "Type your recovery key’s 24 words, then pair with your backup device."
    );
    assert_eq!(
        open(routes::rekey_for_locker()).enter().body,
        "Type your recovery key’s 24 words to open Locker again."
    );
    // Locker's wall was the first door: an unnamed one reads as it.
    assert_eq!(
        open(routes::enter(
            wire::WordsEnterPurpose::Rekey,
            wire::WordsEnterOrigin::Unspecified
        ))
        .enter()
        .body,
        "Type your recovery key’s 24 words to open Locker again."
    );
    // A restore has one door, whoever opened it.
    assert_eq!(
        open(routes::enter(
            wire::WordsEnterPurpose::Restore,
            wire::WordsEnterOrigin::Pairing
        ))
        .enter()
        .body,
        "Type your recovery key and the code from your computer."
    );
    // THE DOOR IS KEPT THROUGH DONE: pairing's done points back at the gateway.
    let mut done = filled(routes::rekey_for_pairing(), None);
    done.keeper.set_indexed(1);
    primary(&mut done);
    assert_eq!(
        done.enter().body,
        "The vault made with this key can pair with your backup device now."
    );
    assert_eq!(done.enter().origin, wire::WordsEnterOrigin::Pairing as i32);
}

fn held_phone(route: wire::Route) -> Phone {
    let mut phone = phone(route, "ios");
    // iCloud Keychain (or Block Store in the setup wizard) put the key here.
    phone
        .shell
        .synced
        .insert(secrets::SEED_KEY.to_owned(), "ab".repeat(64));
    phone.serve();
    phone
}

#[test]
fn a_restore_opened_while_the_keychain_holds_a_seed_opens_without_the_grid() {
    let phone = held_phone(routes::restore());
    let state = phone.enter();
    assert!(state.cells.is_empty() && !state.secure);
    assert_eq!(state.title, "Restore your vault");
    assert!(
        state
            .endpoint_label
            .starts_with("Type the code your computer shows.")
    );
    // NO CODE, NO RESTORE (#1080 A23).
    assert!(!state.primary_enabled);
    // With none held, it opens the grid.
    assert_eq!(open(routes::restore()).enter().cells.len(), 24);
}

#[test]
fn a_held_seed_restore_waits_for_the_code_then_restores_and_nothing_held_goes_back_to_entering() {
    let mut phone = held_phone(routes::restore_held());
    primary(&mut phone);
    assert_eq!(
        phone.enter().phase,
        Phase::Entering as i32,
        "a stray tap asks nothing"
    );
    typed(&mut phone, 1, "abandon");
    assert!(
        phone.enter().cells.is_empty(),
        "a typed word has nowhere to land"
    );
    code(&mut phone, " 7f3k q9md ");
    assert!(phone.enter().primary_enabled);
    primary(&mut phone);
    assert_eq!(phone.enter().phase, Phase::Working as i32);
    deliver(&mut phone, nothing_held_on("Office Mac"));
    let state = phone.enter();
    assert_eq!(state.phase, Phase::Entering as i32);
    assert_eq!(
        state.notice,
        "Office Mac has no backup for the recovery key found on this phone."
    );
    assert_eq!(state.words_label, "Type another recovery key");
    primary(&mut phone);
    deliver(
        &mut phone,
        restore_answer(&[("/v/a/vault.db", 0, 3, "")], &[]),
    );
    assert!(phone.enter().finished);
    // The seed is settled once vaults came back; no words are kept.
    assert!(phone.shell.device.contains_key(secrets::SEED_SETTLED));
    assert!(!phone.shell.device.contains_key(secrets::LOCAL_WORDS));
}

#[test]
fn a_held_seed_restore_that_cannot_go_on_says_why_on_a_screen_of_its_own() {
    let cases = [
        (
            restore_refused(wire::ErrorCode::BackupUnreadable),
            "No backup here will open",
        ),
        (
            restore_refused(wire::ErrorCode::BackupFromNewerBuild),
            "Update Centraid",
        ),
        (restore_claimed_unfinished(), "No backup here will open"),
    ];
    for (done, title) in cases {
        let mut phone = held_phone(routes::restore_held());
        code(&mut phone, " 7f3k q9md ");
        primary(&mut phone);
        deliver(&mut phone, done);
        let state = phone.enter();
        assert_eq!(state.phase, Phase::Stopped as i32, "{title}");
        assert_eq!(state.title, title);
        assert_eq!(state.notice, "");
    }
}

/// **#1214, S-2.** A restore from the keychain's key asks before an unproven newest or an older
/// backup, as a typed one does, and the yes restores from the same key.
#[test]
fn a_held_seed_restore_asks_before_an_unproven_or_older_backup_and_the_yes_restores() {
    for older in [false, true] {
        let mut phone = held_phone(routes::restore_held());
        code(&mut phone, " 7f3k q9md ");
        primary(&mut phone);
        let asked = if older {
            restore_offer(1_794_346_800_000, 1_794_260_400_000)
        } else {
            restore_unproven(1_794_346_800_000)
        };
        deliver(&mut phone, asked);
        assert_eq!(phone.enter().phase, Phase::Offer as i32);
        phone.send_enter(K::Primary(wire::WordsPrimary {}));
        assert_eq!(phone.enter().phase, Phase::Working as i32);
        deliver(
            &mut phone,
            restore_answer(&[("/v/a/vault.db", 0, 3, "")], &[]),
        );
        assert!(phone.enter().finished);
    }
}

#[test]
fn a_held_seed_restore_offers_the_grid_instead_keeping_the_typed_code() {
    let mut phone = held_phone(routes::restore_held());
    code(&mut phone, "7F3K-Q9MD");
    assert_eq!(phone.enter().words_label, "Type another recovery key");
    phone.send_enter(K::UseWords(wire::WordsUseWords {}));
    let state = phone.enter();
    assert_eq!(state.cells.len(), 24);
    assert!(state.secure);
    assert_eq!(state.endpoint, "7F3K-Q9MD");
    assert_eq!(state.words_label, "");
    assert!(!state.primary_enabled);
    // Only a held restore has a grid to go to.
    let mut rekey = open(routes::rekey_for_locker());
    let before = rekey.enter().clone();
    rekey.send_enter(K::UseWords(wire::WordsUseWords {}));
    assert_eq!(*rekey.enter(), before);
}

#[test]
fn a_held_restore_says_the_key_was_found_on_this_phone_and_a_typed_one_says_neither() {
    let held = held_phone(routes::restore_held());
    let state = held.enter();
    assert_eq!(state.held_found, "Recovery key found");
    assert_eq!(state.held_place, "On this phone");

    // The grid a member types into has no such card.
    let state = open(routes::restore()).enter().clone();
    assert!(state.held_found.is_empty() && state.held_place.is_empty());
}

#[test]
fn leaving_drops_every_word() {
    let mut phone = filled(routes::restore(), Some(CODE));
    phone.send_enter(K::Secondary(wire::WordsSecondary {}));
    let state = phone.enter();
    assert!(state.finished);
    assert!(state.cells.is_empty() && !state.secure);
}

#[test]
fn a_late_answer_to_a_screen_that_was_left_changes_nothing() {
    let mut phone = filled(routes::restore(), Some(CODE));
    primary(&mut phone);
    phone.send_enter(K::Dismissed(wire::WordsDismissed {}));
    deliver(
        &mut phone,
        restore_answer(&[("/v/a/vault.db", 0, 1, "")], &[]),
    );
    assert!(phone.enter().finished);
}

/// A pairing code the gateway's own parser reads (version 3), naming its device.
const NAMED_CODE: &str = r#"{"v":3,"gw":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","addrs":["192.168.1.20:7443"],"secret":"0123456789abcdef0123456789abcdef","exp_ms":1,"label":"Studio Mac mini"}"#;

/// **RestoreNone, RestoreNewer, RestoreUnfinished (BA-9, N-12).** A restore that stops with
/// nothing to take is a screen of its own: what happened, the backup device by the name its code
/// gives, and a way on. No word is drawn, nothing was stored, and Close leaves.
#[test]
fn a_restore_that_cannot_go_on_says_why_on_a_screen_of_its_own() {
    let cases = [
        (
            restore_refused(wire::ErrorCode::BackupUnreadable),
            "No backup here will open",
            "This version of Centraid can’t open this backup. If another computer has a backup, type its code.",
            "Its newest backup won’t open.",
            "Type another code",
        ),
        (
            restore_refused(wire::ErrorCode::BackupFromNewerBuild),
            "Update Centraid",
            "A newer Centraid made this backup. Update Centraid.",
            "Its newest backup was made by a newer Centraid.",
            "",
        ),
        (
            restore_claimed_unfinished(),
            "No backup here will open",
            "Your old phone has stopped, but this phone couldn’t finish restoring. Restore again to finish.",
            "Nothing was changed on this phone.",
            "Type another code",
        ),
    ];
    for (done, title, body, detail, another) in cases {
        let mut phone = filled(routes::restore(), Some(NAMED_CODE));
        primary(&mut phone);
        deliver(&mut phone, done);
        let state = phone.enter();
        assert_eq!(state.phase, Phase::Stopped as i32, "{title}");
        assert_eq!(state.title, title);
        assert_eq!(state.body, body);
        assert_eq!(state.notice, "", "the body says it once");
        assert_eq!(state.offer_rows.len(), 1);
        assert_eq!(state.offer_rows[0].title, "Studio Mac mini");
        assert_eq!(state.offer_rows[0].detail, detail);
        assert!(!state.offer_rows[0].opens);
        assert_eq!(state.another_label, another);
        assert_eq!(state.primary_label, "");
        assert_eq!(state.secondary_label, "Close");
        assert!(state.cells.is_empty() && !state.secure, "no word is drawn");
        assert_eq!(state.endpoint_label, "");
        assert!(!phone.shell.device.contains_key(secrets::LOCAL_SEED));

        // A STRAY PRIMARY DOES NOTHING; another backup device goes back to the scan step.
        phone.send_enter(K::Primary(wire::WordsPrimary {}));
        assert_eq!(phone.enter().phase, Phase::Stopped as i32);
        if !another.is_empty() {
            phone.send_enter(K::Another(wire::WordsAnother {}));
            let state = phone.enter();
            assert_eq!(state.phase, Phase::Entering as i32);
            assert_eq!(state.endpoint, "");
            assert!(state.offer_rows.is_empty());
            assert_eq!(state.cells[0].typed, "abandon", "the words stay");
        }
    }
}

/// A typed short code names nothing until the backup device answers: the answer's name is the
/// one source, and with none the card says "Your computer".
#[test]
fn a_stopped_restore_after_a_typed_code_names_the_device_the_answer_named() {
    for (done, title) in [
        (
            restore_claimed_unfinished_on("Sara’s Mac mini"),
            "Sara’s Mac mini",
        ),
        (restore_claimed_unfinished(), "Your computer"),
        (
            restore_refused(wire::ErrorCode::BackupUnreadable),
            "Your computer",
        ),
    ] {
        let mut phone = filled(routes::restore(), Some("7F3K-Q9MD"));
        primary(&mut phone);
        deliver(&mut phone, done);
        let state = phone.enter();
        assert_eq!(state.phase, Phase::Stopped as i32);
        assert_eq!(state.offer_rows.len(), 1);
        assert_eq!(state.offer_rows[0].title, title);
    }
}

/// A code with no name of its own (pasted by hand, an older gateway) still names the device by
/// the host it dials.
#[test]
fn a_stopped_restore_names_a_device_without_a_label_by_its_host() {
    let unnamed = NAMED_CODE.replace(r#","label":"Studio Mac mini""#, "");
    let mut phone = filled(routes::restore(), Some(&unnamed));
    primary(&mut phone);
    deliver(
        &mut phone,
        restore_refused(wire::ErrorCode::BackupUnreadable),
    );
    assert_eq!(phone.enter().offer_rows[0].title, "192.168.1.20");
}

/// **RestoreWorking (BA-9).** Until the first byte count arrives (RestoreRecords then takes over),
/// the form is gone: the title, the promise that nothing changes before the key is checked, and
/// what is happening.
#[test]
fn a_working_restore_draws_no_form() {
    let mut phone = filled(routes::restore(), Some(CODE));
    primary(&mut phone);
    let state = phone.enter();
    assert_eq!(state.phase, Phase::Working as i32);
    assert_eq!(state.title, "Restore your vault");
    assert_eq!(
        state.body,
        "Your recovery key is checked before anything on this phone changes."
    );
    assert!(state.cells.is_empty(), "the grid is hidden");
    assert_eq!(state.endpoint_label, "");
    assert_eq!(state.endpoint, "");
    assert_eq!(state.primary_label, "");
    // The board's round X: leaving drops the words, as on every phase.
    assert_eq!(state.secondary_label, "Cancel");
}
