//! The Import row sits in the band every notes tab shares: a picked file previews and imports from
//! each tab, and several files import as one.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::notes as note_reads;
use centraid_domain::read::Args;

use super::promise_support::{last, open, phone, read, rendered, send, send_all, stage_bytes, tap};

fn picked(
    handle: &centraid_core::Handle,
    files: &[(&str, &str)],
) -> wire::shell_effect_result::Outcome {
    wire::shell_effect_result::Outcome::Picked(wire::ShellPicked {
        items: files
            .iter()
            .map(|(name, text)| wire::ShellPickedItem {
                name: (*name).to_owned(),
                media_type: "text/markdown".to_owned(),
                size: text.len() as u64,
                stage_handle: Some(stage_bytes(handle, "text/markdown", text.as_bytes())),
                ..Default::default()
            })
            .collect(),
    })
}

fn asked_to_pick(response: &wire::RoomResponse) -> (u64, bool) {
    response
        .effects
        .iter()
        .find_map(|effect| match effect.kind.as_ref() {
            Some(wire::shell_effect::Kind::PickFile(pick)) => {
                Some((effect.effect_id, pick.multiple))
            }
            _ => None,
        })
        .expect("Import asks the shell to pick files")
}

fn notes_held(handle: &centraid_core::Handle) -> usize {
    read(handle, &note_reads::LIST, &Args::new()).len()
}

#[test]
fn import_previews_and_imports_from_every_tab_that_shows_the_row() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "notes-import");
    let mut held = notes_held(&handle);

    for (key, name) in [
        ("notes", "one"),
        ("notes/notebooks", "two"),
        ("notes/journal", "three"),
    ] {
        let tab = open(&handle, key);
        let (effect, multiple) =
            asked_to_pick(&send_all(&handle, tab.instance, tap("more/import")));
        assert!(multiple, "{key}: several files may be picked");
        let text = format!("# {name} note\n\nWords of the {name} note.");
        let previewed = send_all(
            &handle,
            tab.instance,
            wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
                effect_id: effect,
                outcome: Some(picked(&handle, &[(&format!("{name}.md"), &text)])),
            }),
        );
        let page = rendered(&last(previewed));
        assert!(
            page.contains("Ready to import") && page.contains("Import 1 note"),
            "{key}: the preview shows: {page}"
        );
        assert_eq!(notes_held(&handle), held, "{key}: a preview writes nothing");
        send(&handle, &tab, tap("import/confirm"));
        held += 1;
        assert_eq!(notes_held(&handle), held, "{key}: confirm imports");
    }
}

#[test]
fn several_picked_files_preview_and_import_as_one() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "notes-import-many");
    let before = notes_held(&handle);
    let tab = open(&handle, "notes/notebooks");
    let (effect, _) = asked_to_pick(&send_all(&handle, tab.instance, tap("more/import")));
    let previewed = send_all(
        &handle,
        tab.instance,
        wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
            effect_id: effect,
            outcome: Some(picked(
                &handle,
                &[
                    ("a.md", "# Alpha\n\nFirst."),
                    ("b.md", "# Beta\n\nSecond, with [[Alpha]]."),
                    ("c.txt", "# Gamma\n\nThird."),
                ],
            )),
        }),
    );
    let page = rendered(&last(previewed));
    assert!(page.contains("Import 3 notes"), "{page}");
    send(&handle, &tab, tap("import/confirm"));
    assert_eq!(notes_held(&handle), before + 3);
}
