//! A one-time-code key read from a QR code (#1301).

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_core::rooms::RoomCtx as _;
use centraid_vault::commands::locker::field_id_of;
use wire::shell_effect_result::Outcome;

use super::locker_form::{field, only_item, secret, unlocked};
use super::room_support::*;

const SEED: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";

fn code_link() -> String {
    format!("otpauth://totp/Harbour%20Rail:alex@example.com?secret={SEED}&issuer=Harbour%20Rail")
}

fn form(handle: &Handle) -> wire::RoomShown {
    let form = open(handle, "locker/new", true);
    change_text(handle, form.instance, "field/title", "Harbour Rail");
    first(change_flag(handle, form.instance, "field/more", true))
}

fn scan(response: &wire::RoomResponse) -> (u64, wire::ShellScanCode) {
    response
        .effects
        .iter()
        .find_map(|effect| match &effect.kind {
            Some(wire::shell_effect::Kind::ScanCode(scan)) => {
                Some((effect.effect_id, scan.clone()))
            }
            _ => None,
        })
        .expect("the phone is asked to scan")
}

fn scanned(text: &str) -> Outcome {
    Outcome::Scanned(wire::ShellScanned {
        text: text.to_owned(),
        type_instead: false,
    })
}

fn code_from(handle: &Handle, item: &str) -> String {
    handle
        .locker_otp_code(item, &field_id_of(item, "otp_seed"))
        .expect("the kept key makes codes")
        .code
}

fn code_of_seed(handle: &Handle) -> String {
    centraid_core::locker_totp::code_at(SEED, handle.now_ms())
        .expect("a code")
        .code
}

fn heard(handle: &Handle, form: &wire::RoomShown, outcome: Outcome) -> wire::RoomResponse {
    let (effect, _) = scan(&tap(handle, form.instance, "scan/otp_seed"));
    effect_answer(handle, form.instance, effect, outcome)
}

fn new_login(handle: &Handle, no_camera: bool, pickers_leave: bool) -> wire::RoomShown {
    let opened = first(room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "locker/new".to_owned(),
            tab: "home".to_owned(),
            root: true,
            platform: "android".to_owned(),
            no_camera,
            pickers_leave,
            ..Default::default()
        }),
    ));
    first(change_flag(handle, opened.instance, "field/more", true))
}

#[test]
fn a_phone_with_no_camera_is_asked_for_a_picture() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked(dir.path(), "scan-picture");
    let form = new_login(&handle, true, false);
    let (_, page) = scan(&tap(&handle, form.instance, "scan/otp_seed"));
    assert_eq!(page.title, "Choose a picture of the QR code");
    assert_eq!(page.picture_label, "Choose a picture of it");
}

#[test]
fn a_picture_is_not_offered_where_choosing_it_would_lock_locker() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked(dir.path(), "scan-leaves");
    let form = new_login(&handle, false, true);
    let (_, page) = scan(&tap(&handle, form.instance, "scan/otp_seed"));
    assert_eq!(page.title, "Point at the QR code");
    assert_eq!(page.picture_label, "");
    let form = new_login(&handle, true, true);
    assert!(field(&form, "field/otp_seed").accessory.is_none());
}

#[test]
fn a_scanned_key_goes_hidden_into_the_form_and_is_kept_by_save() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked(dir.path(), "scan-kept");
    let form = form(&handle);
    let key = field(&form, "field/otp_seed")
        .accessory
        .as_ref()
        .expect("a key");
    assert_eq!(key.label, "Scan a QR code");
    let (_, asked) = scan(&tap(&handle, form.instance, "scan/otp_seed"));
    assert_eq!(
        asked.body,
        "The website shows it when you turn on two-step sign-in. The code goes into “Harbour Rail”."
    );
    assert_eq!(asked.type_label, "Type the setup key");

    let answer = heard(&handle, &form, scanned(&code_link()));
    let form = first(answer);
    let seed = secret(&form, "field/otp_seed");
    assert_eq!(seed.value, SEED);
    assert!(!seed.shown);
    assert!(field(&form, "field/otp_seed").error.is_empty());
    tap(&handle, form.instance, "form/save");
    let item = only_item(&handle);
    assert_eq!(code_from(&handle, &item), code_of_seed(&handle));
}

#[test]
fn a_new_item_with_no_title_yet_is_not_named() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked(dir.path(), "scan-untitled");
    let form = open(&handle, "locker/new", true);
    change_flag(&handle, form.instance, "field/more", true);
    let (_, asked) = scan(&tap(&handle, form.instance, "scan/otp_seed"));
    assert_eq!(
        asked.body,
        "The website shows it when you turn on two-step sign-in."
    );
}

#[test]
fn a_code_for_anything_else_is_refused_in_words_that_hold_none_of_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked(dir.path(), "scan-refused");
    let form = form(&handle);
    for (code, said) in [
        ("", "There is no QR code in that picture."),
        ("https://made-up.example/x", "opens a website"),
        (
            "WIFI:T:WPA;S:MadeUp;P:made-up-words;;",
            "joins a Wi-Fi network",
        ),
        ("FIDO:/0123456789", "signs in with a passkey"),
        (
            "otpauth-migration://offline?data=bWFkZS11cA",
            "moves several accounts",
        ),
        ("made-up-words", "is not for one-time codes"),
        (SEED, "is not for one-time codes"),
        (
            "otpauth://totp/MadeUp?issuer=MadeUp",
            "Couldn’t find a setup key",
        ),
        ("otpauth://totp/MadeUp?secret=GEZDGNBV", "too short"),
        (
            "otpauth://hotp/MadeUp?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&counter=1",
            "counter-based",
        ),
        (
            "otpauth://totp/MadeUp?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&digits=8",
            "six digits",
        ),
    ] {
        let shown = first(heard(&handle, &form, scanned(code)));
        let seed = field(&shown, "field/otp_seed");
        assert!(seed.error.contains(said), "{code}: {}", seed.error);
        for piece in ["made-up", "MadeUp", "GEZD", "0123456789", "bWFk"] {
            assert!(!seed.error.contains(piece), "{}", seed.error);
        }
        assert!(secret(&shown, "field/otp_seed").value.is_empty(), "{code}");
    }
}

#[test]
fn closing_the_camera_or_typing_instead_changes_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked(dir.path(), "scan-closed");
    let form = form(&handle);
    change_text(&handle, form.instance, "field/otp_seed", SEED);
    for outcome in [
        Outcome::Failed(wire::ShellFailed {
            cancelled: true,
            ..Default::default()
        }),
        Outcome::Scanned(wire::ShellScanned {
            text: String::new(),
            type_instead: true,
        }),
    ] {
        let answer = heard(&handle, &form, outcome);
        for shown in &answer.shown {
            assert!(field(shown, "field/otp_seed").error.is_empty());
        }
    }
    tap(&handle, form.instance, "form/save");
    let item = only_item(&handle);
    assert_eq!(code_from(&handle, &item), code_of_seed(&handle));
}

#[test]
fn a_camera_the_phone_refuses_says_where_to_allow_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked(dir.path(), "scan-denied");
    let form = form(&handle);
    let shown = first(heard(
        &handle,
        &form,
        Outcome::Failed(wire::ShellFailed {
            reason: centraid_screens::effect_reason::DENIED.to_owned(),
            ..Default::default()
        }),
    ));
    let error = &field(&shown, "field/otp_seed").error;
    assert!(error.contains("Camera"), "{error}");
}

#[test]
fn a_code_read_after_locker_locked_goes_nowhere() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = unlocked(dir.path(), "scan-late");
    let form = form(&handle);
    let (effect, _) = scan(&tap(&handle, form.instance, "scan/otp_seed"));
    background(&handle);
    handle.locker_lock().expect("locks");
    foreground(&handle);
    let late = effect_answer(&handle, form.instance, effect, scanned(&code_link()));
    assert!(!format!("{late:?}").contains(SEED));
    handle.locker_unlock().expect("opens");
    let form = open(&handle, "locker/new", true);
    let more = first(change_flag(&handle, form.instance, "field/more", true));
    assert!(secret(&more, "field/otp_seed").value.is_empty());
}
