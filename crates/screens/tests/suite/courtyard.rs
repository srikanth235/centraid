//! THE COURTYARD (owner rulings 2026-12-09 and 2026-12-10): Welcome's four rooms, Connect your apps,
//! Home's courtyard mark and day-one card, the "Finish setting up" sheet, and the settings row that
//! picks the app's icon.

use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_screens::room::snapshot;
use centraid_vault::clock::FixedClock;

use super::room_support::{NOW, bare_phone, change_option, command, open, phone, tap, text};
use serde_json::json;

fn setup_of(shown: &wire::RoomShown) -> Option<wire::RoomSetup> {
    let room = shown.room.as_ref()?;
    let Some(wire::room::State::Ready(ready)) = &room.state else {
        return None;
    };
    ready.blocks.iter().find_map(|block| match &block.kind {
        Some(wire::room_block::Kind::Setup(setup)) => Some(setup.clone()),
        _ => None,
    })
}

fn lockup_of(shown: &wire::RoomShown) -> wire::RoomLockup {
    shown
        .room
        .as_ref()
        .and_then(|room| room.header.as_ref())
        .and_then(|header| header.lockup.clone())
        .expect("Home's lockup")
}

fn mark_of(shown: &wire::RoomShown) -> (u32, u32, u32) {
    let mark = lockup_of(shown).courtyard.expect("the courtyard mark");
    (mark.lit, mark.half, mark.coming)
}

fn welcomed_home(handle: &centraid_core::Handle) -> wire::RoomShown {
    let welcome = open(handle, "home", true);
    let connect = super::room_support::first(tap(handle, welcome.instance, "welcome/start"));
    assert_eq!(super::room_support::key_of(&connect), "connect");
    super::room_support::first(tap(handle, connect.instance, "connect/continue"))
}

#[test]
fn welcome_is_four_rooms_of_one_courtyard_in_abcd_order() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "courtyard-welcome");
    let welcome = open(&handle, "home", true);
    let room = welcome.room.as_ref().expect("room");
    snapshot::assert_room("day_one_welcome", room);
    let Some(wire::room::State::Ready(ready)) = &room.state else {
        panic!("welcome is ready");
    };
    let Some(wire::room_block::Kind::Intro(intro)) = ready.blocks[0].kind.clone() else {
        panic!("welcome is one intro");
    };
    assert_eq!(intro.body, "Your apps, backups, chat and data, all yours.");
    let points: Vec<(&str, u32)> = intro
        .points
        .iter()
        .map(|point| {
            let glyph = point.glyph.as_ref().expect("a glyph");
            assert!(glyph.icon.is_empty(), "a room of the mark, not an icon");
            (
                point.title.as_str(),
                glyph.mark.as_ref().expect("one room lit").lit,
            )
        })
        .collect();
    assert_eq!(
        points,
        [
            ("Apps, on this phone", 1),
            ("Backups, encrypted", 2),
            ("Chat, kept private", 4),
            ("Data, always yours", 8),
        ]
    );
}

#[test]
fn a_phone_with_no_vault_opens_on_the_same_welcome() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = bare_phone(
        dir.path(),
        "courtyard-no-vault",
        Arc::new(FixedClock::at(NOW)),
    );
    centraid_screens::attach(&handle);
    let welcome = open(&handle, "home", true);
    snapshot::assert_room(
        "first_run_no_vault_welcome",
        welcome.room.as_ref().expect("room"),
    );
}

#[test]
fn get_started_asks_to_connect_the_apps_once_then_home_names_the_next_step() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "courtyard-connect");
    let welcome = open(&handle, "home", true);
    let connect = super::room_support::first(tap(&handle, welcome.instance, "welcome/start"));
    let rendered = text(&connect);
    assert_eq!(super::room_support::key_of(&connect), "connect");
    assert!(rendered.contains("Connect your apps"), "{rendered}");
    assert!(rendered.contains("connect/calendar"), "{rendered}");
    assert_eq!(
        connect
            .room
            .as_ref()
            .and_then(|room| room.foot.as_ref())
            .map(|foot| foot.label.as_str()),
        Some("Continue")
    );

    let home = super::room_support::first(tap(&handle, connect.instance, "connect/continue"));
    assert_eq!(super::room_support::key_of(&home), "home");
    let card = setup_of(&home).expect("day one draws the card");
    assert_eq!(card.title, "Finish setting up");
    assert_eq!(card.body, "Next: Connect your apps");
    assert_eq!(card.progress, "0 of 4 set up");
    assert_eq!(card.selector_id, "setup/open");
    assert_eq!(
        mark_of(&home),
        (0, 0, 1),
        "a fresh vault reads as a start: room A dashed, the rest unlit"
    );
    let lockup = lockup_of(&home);
    assert_eq!(lockup.courtyard_selector_id, "home/courtyard");
    assert!(lockup.status.is_empty(), "day one has no backup line");
    assert!(
        !card.body.contains("ack"),
        "the card never speaks of backup, whose seat is the line"
    );
    assert!(lockup.landed_selector_id.is_empty());
    assert_eq!(
        super::room_support::key_of(&open(&handle, "home", true)),
        "home",
        "Connect your apps is asked once"
    );
}

#[test]
fn the_mark_opens_your_courtyard_with_four_rooms_each_with_its_action() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "courtyard-sheet");
    let home = welcomed_home(&handle);
    let sheet = super::room_support::first(tap(&handle, home.instance, "home/courtyard"));
    assert_eq!(super::room_support::key_of(&sheet), "courtyard");
    let rendered = text(&sheet);
    for said in [
        "Finish setting up",
        "Apps",
        "Backups",
        "Chat",
        "Data",
        "Not connected yet",
        "Not backed up yet",
        "Pair",
        "Not downloaded",
        "Download",
        "Import a file",
        "Bring in what other apps hold, from a file.",
        "Ask about your vault, on this phone.",
        "Import a statement",
        "Import a calendar file",
        "Import contacts",
        "Import notes",
        "Not now",
    ] {
        assert!(rendered.contains(said), "{said}: {rendered}");
    }
    let header = sheet
        .room
        .as_ref()
        .and_then(|room| room.header.as_ref())
        .expect("the sheet's header");
    assert!(header.mark.is_some(), "the small mark leads the title");
    assert!(header.back.is_some(), "the sheet has a dismiss key");
    assert_eq!(header.title, "Finish setting up");
    assert!(!rendered.contains("hero"), "{rendered}");
    let statement = tap(&handle, sheet.instance, "courtyard/import/statement");
    assert!(
        super::room_support::first(statement)
            .room
            .expect("room")
            .key
            .starts_with("money/import"),
    );
    let home = open(&handle, "home", true);
    let card = setup_of(&home).expect("card");
    let sheet = super::room_support::first(tap(&handle, home.instance, &card.selector_id));
    assert_eq!(super::room_support::key_of(&sheet), "courtyard");
    let chat = tap(&handle, sheet.instance, "courtyard/2/go");
    assert_eq!(
        super::room_support::first(chat).room.expect("room").key,
        "chat"
    );
}

#[test]
fn not_now_sets_a_room_aside_and_the_card_moves_to_the_next_step() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "courtyard-not-now");
    let home = welcomed_home(&handle);
    let sheet = super::room_support::first(tap(&handle, home.instance, "home/courtyard"));
    let sheet = super::room_support::first(tap(&handle, sheet.instance, "courtyard/0/later"));
    let rendered = text(&sheet);
    assert!(rendered.contains("Set up"), "{rendered}");
    let home = open(&handle, "home", true);
    let card = setup_of(&home).expect("card");
    assert_eq!(card.body, "Next: Download the assistant");
    assert_eq!(
        card.progress, "0 of 4 set up",
        "a step set aside is not one done"
    );
    assert_eq!(
        mark_of(&home),
        (0, 0, 4),
        "a room set aside is unlit, not dashed"
    );
    let sheet = super::room_support::first(tap(&handle, home.instance, "home/courtyard"));
    tap(&handle, sheet.instance, "courtyard/0/later");
    let card = setup_of(&open(&handle, "home", true)).expect("card");
    assert_eq!(
        card.body, "Next: Connect your apps",
        "Set up brings it back"
    );
}

#[test]
fn a_vault_with_imported_contacts_has_no_card_and_its_mark_agrees_with_the_tiles() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "courtyard-seeded");
    welcomed_home(&handle);
    command(
        &handle,
        "person.import_vcf",
        json!({
            "arrived_via": "vcard",
            "arrived_label": "contacts.vcf",
            "cards": "BEGIN:VCARD\nVERSION:3.0\nFN:Ada Lindel\nN:Lindel;Ada;;;\nEND:VCARD\n",
        }),
        "ada",
    );
    let home = open(&handle, "home", true);
    assert!(setup_of(&home).is_none(), "the card is day one only");
    let (lit, half, _) = mark_of(&home);
    assert_eq!(lit & 8, 8, "imported data fills room D");
    assert_eq!(
        half & 1,
        1,
        "People's tile holds data, so room A is partly done, never unlit"
    );
    let sheet = super::room_support::first(tap(&handle, home.instance, "home/courtyard"));
    let rendered = text(&sheet);
    assert!(rendered.contains("Last import: contacts.vcf"), "{rendered}");
    assert!(
        rendered.contains("Not connected yet") && rendered.contains("0 of"),
        "{rendered}"
    );
    assert!(
        !rendered.contains("Partly"),
        "nothing is connected, so no app reads Partly: {rendered}"
    );
}

#[test]
fn importing_a_note_file_ends_day_one_and_fills_room_d() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = super::promise_support::phone(dir.path(), "courtyard-import");
    let before = welcomed_home(&handle);
    assert!(setup_of(&before).is_some());
    assert_eq!(mark_of(&before).0 & 8, 0);

    let notes = super::promise_support::open(&handle, "notes");
    let asked = super::promise_support::send_all(
        &handle,
        notes.instance,
        super::promise_support::tap("more/import"),
    );
    let effect = asked
        .effects
        .iter()
        .find(|effect| matches!(effect.kind, Some(wire::shell_effect::Kind::PickFile(_))))
        .expect("Import asks the shell to pick files")
        .effect_id;
    let text = "# Imported\n\nWords.";
    super::promise_support::send_all(
        &handle,
        notes.instance,
        wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
            effect_id: effect,
            outcome: Some(wire::shell_effect_result::Outcome::Picked(
                wire::ShellPicked {
                    items: vec![wire::ShellPickedItem {
                        name: "imported.md".to_owned(),
                        media_type: "text/markdown".to_owned(),
                        size: text.len() as u64,
                        stage_handle: Some(super::promise_support::stage_bytes(
                            &handle,
                            "text/markdown",
                            text.as_bytes(),
                        )),
                        ..Default::default()
                    }],
                },
            )),
        }),
    );
    super::promise_support::send(
        &handle,
        &notes,
        super::promise_support::tap("import/confirm"),
    );

    let after = open(&handle, "home", true);
    assert!(
        setup_of(&after).is_none(),
        "the vault holds content: no card"
    );
    assert_eq!(mark_of(&after).0, 8, "room D is lit and nothing else");
}

fn settings_text(handle: &centraid_core::Handle, platform: &str) -> (wire::RoomShown, String) {
    let shown = super::room_support::first(super::room_support::room_call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "settings".to_owned(),
            tab: "home".to_owned(),
            root: true,
            platform: platform.to_owned(),
            ..Default::default()
        }),
    ));
    let rendered = text(&shown);
    (shown, rendered)
}

#[test]
fn the_app_icon_row_is_ios_only_and_sends_the_choice_to_the_shell() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "courtyard-icon");
    let (_, android) = settings_text(&handle, "android");
    assert!(!android.contains("App icon"), "{android}");
    let (shown, ios) = settings_text(&handle, "ios");
    assert!(ios.contains("App icon"), "{ios}");
    for option in ["Light", "Dark", "Mono"] {
        assert!(ios.contains(option), "{option}: {ios}");
    }
    let chosen = change_option(&handle, shown.instance, "choice/launcher", "mono");
    let set = chosen.effects.iter().find_map(|effect| match &effect.kind {
        Some(wire::shell_effect::Kind::SetAppIcon(icon)) => Some(icon.name.clone()),
        _ => None,
    });
    assert_eq!(set.as_deref(), Some("mono"));
    let (_, again) = settings_text(&handle, "ios");
    assert!(
        again.contains("Mono") && again.contains("selected"),
        "{again}"
    );
}
