//! The Docs Add sheet stores picked file bytes before returning to Recents.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::docs as docs_reads;
use centraid_domain::read::Args;

use super::promise_support::{
    bare_phone, last, open, phone, read, rendered, send_all, stage_bytes, tap,
};

fn status_lines(response: &wire::RoomResponse) -> String {
    response
        .shown
        .iter()
        .filter_map(|shown| shown.room.as_ref()?.status_line.as_ref())
        .map(|line| line.sentence.as_str())
        .collect::<Vec<_>>()
        .join(" | ")
}

#[test]
fn docs_add_sheet_stores_a_picked_pdf_and_keeps_it_after_reopen() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "docs-pdf-import");
    let docs = open(&handle, "docs");
    let add_sheet = send_all(&handle, docs.instance, tap("header/add"));
    let add = last(add_sheet);
    let asked = send_all(&handle, add.instance, tap("add/file"));
    let picked = asked
        .effects
        .iter()
        .find_map(|effect| match effect.kind.as_ref() {
            Some(wire::shell_effect::Kind::PickFile(pick)) => Some((effect.effect_id, pick)),
            _ => None,
        })
        .unwrap_or_else(|| {
            panic!(
                "Choose file did not request a system file: {:?}",
                asked.effects
            )
        });
    let (effect, pick) = picked;
    assert!(!pick.multiple);
    assert!(pick.types.is_empty());

    let mut pdf = b"%PDF-1.4\n".to_vec();
    pdf.resize(13_120, b' ');
    let picked = send_all(
        &handle,
        add.instance,
        wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
            effect_id: effect,
            outcome: Some(wire::shell_effect_result::Outcome::Picked(
                wire::ShellPicked {
                    items: vec![wire::ShellPickedItem {
                        name: "ticket.pdf".to_owned(),
                        media_type: "application/pdf".to_owned(),
                        size: pdf.len() as u64,
                        stage_handle: Some(stage_bytes(&handle, "application/pdf", &pdf)),
                        ..Default::default()
                    }],
                },
            )),
        }),
    );
    let outcome = status_lines(&picked);
    let root = last(picked);
    assert_eq!(
        root.room.as_ref().map(|room| room.key.as_str()),
        Some("docs"),
        "Docs import result: {outcome}"
    );
    assert!(
        rendered(&root).contains("ticket.pdf"),
        "Docs import result: {outcome}; screen: {}",
        rendered(&root)
    );

    let docs = read(&handle, &docs_reads::TOP_LEVEL, &Args::new());
    assert_eq!(docs.len(), 1, "Docs import result: {outcome}");
    assert_eq!(docs[0].title, "ticket.pdf");
    assert_eq!(docs[0].media_type, "application/pdf");
    assert_eq!(docs[0].size, 13_120);

    handle.close();
    let reopened = bare_phone(dir.path(), "docs-pdf-import-reopened");
    reopened
        .open_own_bytes(dir.path().join("vault.bytes"))
        .expect("the byte store reopens");
    centraid_screens::attach(&reopened);
    let docs = read(&reopened, &docs_reads::TOP_LEVEL, &Args::new());
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0].title, "ticket.pdf");
    assert_eq!(docs[0].size, 13_120);
}

#[test]
fn a_scan_the_camera_was_refused_for_says_so() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "docs-scan-refused");
    let docs = open(&handle, "docs");
    let add = last(send_all(&handle, docs.instance, tap("header/add")));
    let asked = send_all(&handle, add.instance, tap("add/scan"));
    let said = status_lines(&send_all(
        &handle,
        add.instance,
        wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
            effect_id: asked.effects[0].effect_id,
            outcome: Some(wire::shell_effect_result::Outcome::Failed(
                wire::ShellFailed {
                    reason: "denied".to_owned(),
                    ..Default::default()
                },
            )),
        }),
    ));
    assert_eq!(said, "Camera access is off. Turn it on in Settings.");
}
