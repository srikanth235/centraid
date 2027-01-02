//! A one-time-code key read from a QR code (#1301). The phone's camera page answers the code's text and
//! draws none of it; what is for one-time codes goes hidden into the field it was scanned for, and is
//! kept only when the member saves the item.

use centraid_api_proto::core_v1 as wire;
use centraid_core::locker_totp::{ScanRefusal, SeedRefusal, seed_in_code};
use wire::shell_effect_result::Outcome as Answer;
use zeroize::Zeroizing;

use super::attachments::camera_refused;
use super::blocks;
use super::door::Door;
use super::screen::{Build, Input, Outcome};
use super::selector::Handler;
use crate::strings::{Locale, fill, locker as words, shared};

const EN: Locale = Locale::En;
pub(super) const SCAN: &str = "scan:";
pub(super) const SCANNED: &str = "scanned:";

/// The key beside the code field `name`, on a phone with a way to read a code.
pub(super) fn key(b: &mut Build<'_>, name: &str) -> Option<wire::RoomAction> {
    (b.door.has_camera() || b.door.picks_in_app()).then(|| {
        blocks::action(
            &mut b.sel,
            &format!("scan/{name}"),
            &words::scan_key(EN),
            "",
            Handler::Tag(format!("{SCAN}{name}")),
        )
    })
}

pub(super) fn ask(name: &str, title: &str, door: &dyn Door) -> Outcome {
    let title = title.trim();
    Outcome::effect(
        &format!("{SCANNED}{name}"),
        wire::shell_effect::Kind::ScanCode(wire::ShellScanCode {
            title: if door.has_camera() {
                words::scan_title(EN)
            } else {
                words::scan_title_picture(EN)
            },
            body: if title.is_empty() {
                words::scan_body_new(EN)
            } else {
                fill(&words::scan_body(EN), &[("title", title)])
            },
            close_label: shared::kit_cancel(EN),
            light_label: words::scan_light(EN),
            picture_label: if door.picks_in_app() {
                words::scan_picture(EN)
            } else {
                String::new()
            },
            type_label: words::scan_type(EN),
        }),
    )
}

/// The key the phone read, `None` when the member closed the page or would rather type, or why the code
/// is of no use here.
pub(super) fn heard(input: &Input) -> Result<Option<Zeroizing<String>>, String> {
    let Input::Effect(result) = input else {
        return Ok(None);
    };
    match &result.outcome {
        Some(Answer::Scanned(scanned)) if scanned.type_instead => Ok(None),
        Some(Answer::Scanned(scanned)) => seed_in_code(&scanned.text)
            .map(|seed| Some(Zeroizing::new(seed)))
            .map_err(why),
        Some(Answer::Failed(failed)) if failed.cancelled => Ok(None),
        Some(Answer::Failed(failed)) => {
            Err(camera_refused(failed).unwrap_or_else(|| words::scan_failed(EN)))
        }
        _ => Err(words::scan_failed(EN)),
    }
}

fn why(refusal: ScanRefusal) -> String {
    match refusal {
        ScanRefusal::Nothing => words::scan_nothing(EN),
        ScanRefusal::Website => words::scan_website(EN),
        ScanRefusal::Wifi => words::scan_wifi(EN),
        ScanRefusal::Passkey => words::scan_passkey(EN),
        ScanRefusal::Several => words::scan_several(EN),
        ScanRefusal::Other => words::scan_other(EN),
        ScanRefusal::Seed(SeedRefusal::NotASeed) => words::scan_damaged(EN),
        ScanRefusal::Seed(refusal) => refusal.sentence().to_owned(),
    }
}
