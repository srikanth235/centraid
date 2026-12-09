//! THE COURTYARD (owner rulings 2026-12-09): Welcome's four rooms, Home's setup card, and the
//! settings row that picks the app's icon.

use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_screens::room::snapshot;
use centraid_vault::clock::FixedClock;

use super::room_support::{NOW, bare_phone, change_option, open, phone, tap, text};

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

fn welcomed_home(handle: &centraid_core::Handle) -> wire::RoomShown {
    let welcome = open(handle, "home", true);
    let home = tap(handle, welcome.instance, "welcome/start");
    super::room_support::shown_at(&home, "home")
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
    assert_eq!(
        intro.body,
        "Apps, Backups, Chat and your Data: four rooms of one courtyard, all yours."
    );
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
fn home_opens_on_the_setup_card_with_every_room_still_to_set_up() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "courtyard-card");
    let home = welcomed_home(&handle);
    let card = setup_of(&home).expect("day one draws the setup card");
    assert_eq!(card.title, "Finish your courtyard");
    assert_eq!(card.body, "Each room you set up fills in the mark.");
    assert_eq!(card.mark_label, "0 of 4 rooms ready");
    let steps: Vec<(&str, bool, Option<&str>)> = card
        .steps
        .iter()
        .map(|step| {
            (
                step.title.as_str(),
                step.done,
                step.action.as_ref().map(|action| action.label.as_str()),
            )
        })
        .collect();
    assert_eq!(
        steps,
        [
            ("Apps connected", false, None),
            ("Backed up", false, None),
            ("Chat assistant", false, Some("Download")),
            ("Your data", false, Some("Import")),
        ]
    );
    assert!(card.settle_selector_id.is_empty());
    let lockup = home
        .room
        .as_ref()
        .and_then(|room| room.header.as_ref())
        .and_then(|header| header.lockup.as_ref())
        .expect("the lockup");
    assert!(
        lockup.landed_selector_id.is_empty(),
        "nothing is backed up, so no first backup lands"
    );
    let rendered = text(&home);
    assert!(
        !rendered.contains("Nothing in here yet"),
        "the card replaces the day-zero sentence: {rendered}"
    );
    let drawn: Vec<&str> = rendered
        .lines()
        .skip_while(|line| !line.trim_start().starts_with("setup "))
        .take_while(|line| !line.trim_start().starts_with("widgets"))
        .collect();
    assert_eq!(
        drawn,
        [
            r#"    setup "Finish your courtyard" body="Each room you set up fills in the mark." mark=coming:A/outline label="0 of 4 rooms ready""#,
            r#"      step "Apps connected" room=coming:A/bar:A"#,
            r#"      step "Backed up" room=bar:B"#,
            r#"      step "Chat assistant" room=bar:C"#,
            r#"        action "Download" #setup/download"#,
            r#"      step "Your data" room=bar:D"#,
            r#"        action "Import" #setup/import"#,
        ]
    );
}

#[test]
fn the_download_verb_opens_chat_and_the_import_verb_opens_the_statement_import() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "courtyard-verbs");
    let home = welcomed_home(&handle);
    let card = setup_of(&home).expect("card");
    let selectors: Vec<String> = card
        .steps
        .iter()
        .filter_map(|step| {
            step.action
                .as_ref()
                .map(|action| action.selector_id.clone())
        })
        .collect();
    let chat = tap(&handle, home.instance, &selectors[0]);
    assert_eq!(
        super::room_support::first(chat).room.expect("room").key,
        "chat"
    );
    let home = open(&handle, "home", true);
    let import = tap(&handle, home.instance, &selectors[1]);
    assert!(
        super::room_support::first(import)
            .room
            .expect("room")
            .key
            .starts_with("money/import"),
    );
}

#[test]
fn importing_a_note_file_lights_room_d_and_nothing_else() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = super::promise_support::phone(dir.path(), "courtyard-import");
    let before = setup_of(&welcomed_home(&handle)).expect("card");
    assert!(!before.steps[3].done);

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

    let after = setup_of(&open(&handle, "home", true)).expect("card");
    let done: Vec<bool> = after.steps.iter().map(|step| step.done).collect();
    assert_eq!(done, [false, false, false, true]);
    assert_eq!(after.mark_label, "1 of 4 rooms ready");
    assert!(
        after.steps[3].action.is_none(),
        "a done step offers no verb"
    );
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
