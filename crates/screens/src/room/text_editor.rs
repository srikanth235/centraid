//! What the note and document editors share: the bar above the words, and the question asked before
//! words the vault refused are dropped.

use centraid_api_proto::core_v1 as wire;

use super::blocks::{self, Confirm};
use super::frame::{Frame, room};
use super::screen::{Build, Outcome};
use super::selector::Handler;
use crate::strings::{Locale, shared};

const EN: Locale = Locale::En;
pub(super) const LEAVE: &str = "leave";

/// `held` is whether leaving now would drop words the vault refused.
pub(super) fn bar(b: &mut Build<'_>, key: &str, name: &str, app: &str, held: bool) -> Frame {
    let page = room(wire::RoomKind::Editor, key).title(name);
    if held {
        let label = b.parent_or(app);
        page.back_to(&mut b.sel, &label, Handler::Tag(LEAVE.to_owned()))
    } else {
        page.back_from(b, app)
    }
}

/// The save's state. `refusal` words a save the vault refused.
pub(super) fn saved(phase: wire::RoomAutosavePhase, refusal: &str) -> wire::RoomAutosave {
    let refused = phase == wire::RoomAutosavePhase::Refused;
    wire::RoomAutosave {
        phase: phase as i32,
        label: if refused {
            refusal.to_owned()
        } else {
            shared::autosave_saved(EN)
        },
        refused,
        ..Default::default()
    }
}

pub(super) fn ask_before_dropping(b: &mut Build<'_>, key: &str) -> wire::Room {
    let title = shared::discard_title(EN);
    let confirm = blocks::confirm(
        &mut b.sel,
        Confirm {
            class: wire::RoomConfirmClass::Outlined,
            title: &title,
            body: &shared::discard_words_body(EN),
            warning: "",
            confirm_label: &shared::discard_confirm(EN),
            confirm: Handler::Tag("discard:yes".to_owned()),
            cancel_label: &shared::discard_keep(EN),
            cancel: Handler::Tag("discard:no".to_owned()),
        },
    );
    room(wire::RoomKind::Sheet, key)
        .title(&title)
        .ready(vec![confirm])
        .build()
}

/// The answer to that question; `asking` is false again either way.
pub(super) fn answered(tag: &str, asking: &mut bool) -> Option<Outcome> {
    let out = match tag {
        "discard:yes" => Outcome::pop(),
        "discard:no" => Outcome::default(),
        _ => return None,
    };
    *asking = false;
    Some(out)
}
