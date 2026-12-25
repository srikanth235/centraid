//! Calendar accepts .ics files selected from Files as well as pasted text.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::calendar as calendar_reads;
use centraid_domain::read::Args;

use super::promise_support::{last, open, phone, read, rendered, send_all, stage_bytes, tap};

fn pick_effect(response: &wire::RoomResponse) -> u64 {
    response
        .effects
        .iter()
        .find_map(|effect| match effect.kind.as_ref() {
            Some(wire::shell_effect::Kind::PickFile(pick)) => {
                assert!(!pick.multiple);
                assert!(pick.types.iter().any(|kind| kind == "ics"));
                Some(effect.effect_id)
            }
            _ => None,
        })
        .expect("Choose .ics file opens Files")
}

fn picked(handle: &centraid_core::Handle, text: &str) -> wire::shell_effect_result::Outcome {
    wire::shell_effect_result::Outcome::Picked(wire::ShellPicked {
        items: vec![wire::ShellPickedItem {
            name: "invitation.ics".to_owned(),
            media_type: "text/calendar".to_owned(),
            size: text.len() as u64,
            stage_handle: Some(stage_bytes(handle, "text/calendar", text.as_bytes())),
            ..Default::default()
        }],
    })
}

#[test]
fn calendar_ics_picker_cancel_invalid_and_valid_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "calendar-ics-file");
    let calendar = open(&handle, "calendar");
    let importer = last(send_all(&handle, calendar.instance, tap("more/import-ics")));

    let asked = send_all(&handle, importer.instance, tap("ics/choose-file"));
    let effect = pick_effect(&asked);
    let cancelled = send_all(
        &handle,
        importer.instance,
        wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
            effect_id: effect,
            outcome: Some(wire::shell_effect_result::Outcome::Failed(
                wire::ShellFailed {
                    cancelled: true,
                    ..Default::default()
                },
            )),
        }),
    );
    assert!(cancelled.shown.iter().any(|shown| {
        shown
            .room
            .as_ref()
            .is_some_and(|room| room.key == "calendar/import-ics")
    }));
    assert!(cancelled.effects.is_empty());

    let asked = send_all(&handle, importer.instance, tap("ics/choose-file"));
    let effect = pick_effect(&asked);
    let invalid = send_all(
        &handle,
        importer.instance,
        wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
            effect_id: effect,
            outcome: Some(picked(&handle, "not a calendar")),
        }),
    );
    let invalid_page = rendered(&last(invalid));
    assert!(
        invalid_page.contains("No events found in that file"),
        "{invalid_page}"
    );

    let asked = send_all(&handle, importer.instance, tap("ics/choose-file"));
    let effect = pick_effect(&asked);
    let valid = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:calendar-file-1\r\nSUMMARY:Harbour walk\r\nDTSTART:20261210T153000Z\r\nDTEND:20261210T163000Z\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let imported = send_all(
        &handle,
        importer.instance,
        wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
            effect_id: effect,
            outcome: Some(picked(&handle, valid)),
        }),
    );
    let preview = rendered(&last(imported));
    assert!(preview.contains("Import 1 event"), "{preview}");
    assert!(preview.contains("Already here"), "{preview}");
    let nothing = read(
        &handle,
        &calendar_reads::RANGE_SHORT,
        &Args::new()
            .text("low", "2026-12-10T00:00:00Z")
            .text("high", "2026-12-11T00:00:00Z"),
    );
    assert!(nothing.is_empty(), "nothing is saved before Import");
    let saved = send_all(&handle, importer.instance, tap("ics/import"));
    assert!(rendered(&last(saved)).contains("Imported 1 event"));

    let again = last(send_all(&handle, calendar.instance, tap("more/import-ics")));
    let asked = send_all(&handle, again.instance, tap("ics/choose-file"));
    let effect = pick_effect(&asked);
    let held = send_all(
        &handle,
        again.instance,
        wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
            effect_id: effect,
            outcome: Some(picked(&handle, valid)),
        }),
    );
    let page = rendered(&last(held));
    assert!(
        page.contains("already here") && !page.contains("#ics/import"),
        "{page}"
    );
    let events = read(
        &handle,
        &calendar_reads::RANGE_SHORT,
        &Args::new()
            .text("low", "2026-12-10T00:00:00Z")
            .text("high", "2026-12-11T00:00:00Z"),
    );
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].title, "Harbour walk");
}
