//! A selected vCard is read from held bytes, reviewed, and imported only on confirmation.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::people as people_reads;
use centraid_domain::read::Args;

use super::promise_support::{last, open, phone, read, rendered, send, send_all, stage_bytes, tap};

#[test]
fn people_vcard_picker_previews_then_imports_the_selected_contact() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "people-vcard-import");
    let before = read(&handle, &people_reads::PICKS, &Args::new()).len();
    let people = open(&handle, "people");
    let asked = send_all(&handle, people.instance, tap("more/import"));
    let (effect, multiple) = asked
        .effects
        .iter()
        .find_map(|effect| match effect.kind.as_ref() {
            Some(wire::shell_effect::Kind::PickFile(pick)) => {
                Some((effect.effect_id, pick.multiple))
            }
            _ => None,
        })
        .expect("Import opens the document picker");
    assert!(!multiple);

    let vcard = "BEGIN:VCARD\r\nVERSION:3.0\r\nN:Diaz;Mara;;;\r\nFN:Mara Diaz\r\nEND:VCARD\r\n";
    let preview = send_all(
        &handle,
        people.instance,
        wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
            effect_id: effect,
            outcome: Some(wire::shell_effect_result::Outcome::Picked(
                wire::ShellPicked {
                    items: vec![wire::ShellPickedItem {
                        name: "mara.vcf".to_owned(),
                        media_type: "text/vcard".to_owned(),
                        size: vcard.len() as u64,
                        stage_handle: Some(stage_bytes(&handle, "text/vcard", vcard.as_bytes())),
                        ..Default::default()
                    }],
                },
            )),
        }),
    );
    let preview = last(preview);
    let page = rendered(&preview);
    assert!(
        page.contains("Ready to import")
            && page.contains("New people")
            && page.contains("trailing=\"1\""),
        "{page}"
    );
    assert_eq!(
        read(&handle, &people_reads::PICKS, &Args::new()).len(),
        before
    );

    send(&handle, &preview, tap("import/confirm"));
    let people_after = read(&handle, &people_reads::PICKS, &Args::new());
    assert_eq!(people_after.len(), before + 1);
    assert!(
        people_after
            .iter()
            .any(|person| person.title == "Mara Diaz")
    );
}
