//! THE COURTYARD (owner rulings 2026-12-09 and 2026-12-10): Welcome's four rooms, Connect your apps,
//! Home's courtyard mark and day-one card, the "Your setup" sheet, and the settings row that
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

fn prose_starts_on_one_edge(shown: &wire::RoomShown) -> bool {
    let Some(wire::room::State::Ready(ready)) =
        shown.room.as_ref().and_then(|room| room.state.as_ref())
    else {
        return false;
    };
    let mut prose = ready.blocks.iter().filter_map(|block| match &block.kind {
        Some(wire::room_block::Kind::Prose(prose)) => Some(prose),
        _ => None,
    });
    prose.next().is_some_and(|first| !first.centred) && prose.all(|line| !line.centred)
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
    assert!(rendered.contains("Connections are optional."));
    assert!(rendered.contains("Leave everything off to skip."));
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
    assert_eq!(card.title, "Your setup");
    assert_eq!(card.body, "Download the assistant");
    assert_eq!(card.progress, "Optional");
    assert_eq!(card.selector_id, "setup/open");
    assert_eq!(
        mark_of(&home),
        (0, 0, 4),
        "skipping every switch leaves apps unlit and never asks twice"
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
    assert!(text(&sheet).contains("Skipped"));
    let sheet = super::room_support::first(tap(&handle, sheet.instance, "courtyard/0/go"));
    let rendered = text(&sheet);
    for said in [
        "Your setup",
        "Apps",
        "Backups",
        "Chat",
        "iPhone Calendar",
        "iPhone Photos",
        "iPhone Contacts",
        "iPhone Reminders",
        "Apple Health",
        "Not connected",
        "Not backed up yet",
        "Pair",
        "Not downloaded",
        "Download",
        "Import a file",
        "Ask about your vault, on this phone.",
        "Bank statement",
        "Calendar file",
        "Not now",
    ] {
        assert!(rendered.contains(said), "{said}: {rendered}");
    }
    assert_eq!(rendered.matches("Import").count(), 1, "{rendered}");
    assert_eq!(rendered.matches("Not connected").count(), 5, "{rendered}");
    assert!(!rendered.contains("indent"), "one column: {rendered}");
    assert!(!rendered.contains("of 5"), "{rendered}");
    let header = sheet
        .room
        .as_ref()
        .and_then(|room| room.header.as_ref())
        .expect("the sheet's header");
    assert!(header.mark.is_some(), "the small mark leads the title");
    assert!(header.back.is_some(), "the sheet has a dismiss key");
    assert_eq!(header.title, "Your setup");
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
    let sheet = super::room_support::first(tap(&handle, sheet.instance, "courtyard/0/go"));
    let sheet = super::room_support::first(tap(&handle, sheet.instance, "courtyard/0/later"));
    let rendered = text(&sheet);
    assert!(rendered.contains("Set up"), "{rendered}");
    assert!(rendered.contains("Skipped"), "{rendered}");
    let home = open(&handle, "home", true);
    let card = setup_of(&home).expect("card");
    assert_eq!(card.body, "Download the assistant");
    assert_eq!(
        card.progress, "Optional",
        "a step set aside is not one done"
    );
    assert_eq!(
        mark_of(&home),
        (0, 0, 4),
        "a room set aside is unlit, not dashed"
    );
    let sheet = super::room_support::first(tap(&handle, home.instance, "home/courtyard"));
    tap(&handle, sheet.instance, "courtyard/0/go");
    let card = setup_of(&open(&handle, "home", true)).expect("card");
    assert_eq!(card.body, "Connect your apps", "Set up brings it back");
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
    assert!(rendered.contains("Skipped · Not connected"), "{rendered}");
    assert!(rendered.contains("Not connected"), "{rendered}");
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

#[test]
fn a_skipped_step_keeps_its_name_says_skipped_and_has_one_key() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "courtyard-skipped");
    let home = welcomed_home(&handle);
    let sheet = super::room_support::first(tap(&handle, home.instance, "home/courtyard"));
    let sheet = super::room_support::first(tap(&handle, sheet.instance, "courtyard/0/go"));
    let sheet = super::room_support::first(tap(&handle, sheet.instance, "courtyard/2/later"));
    let rendered = text(&sheet);
    let row = rendered
        .lines()
        .find(|line| line.contains("Not downloaded"))
        .unwrap_or_else(|| panic!("{rendered}"));
    assert!(row.contains("Skipped"), "{row}");
    assert!(row.contains("Download"), "one key, its own: {row}");
    assert!(!rendered.contains("courtyard/2/later"), "{rendered}");
    tap(&handle, sheet.instance, "courtyard/2/go");
    let home = open(&handle, "home", true);
    let sheet = super::room_support::first(tap(&handle, home.instance, "home/courtyard"));
    assert!(
        !text(&sheet).contains("Skipped"),
        "taking the step ends the skip"
    );
}

#[test]
fn back_from_connect_your_apps_returns_to_welcome_and_keeps_what_came_in() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "courtyard-back");
    let welcome = open(&handle, "home", true);
    tap(&handle, welcome.instance, "welcome/start");
    super::room_support::command(
        &handle,
        "person.add",
        json!({ "title": "Grace Hopper" }),
        "courtyard-back-person",
    );
    let again = open(&handle, "home", true);
    assert_eq!(
        super::room_support::key_of(&again),
        "connect",
        "contacts coming in from the store just switched on do not close the page"
    );
    let back = super::room_support::first(tap(&handle, again.instance, "back"));
    assert_eq!(super::room_support::key_of(&back), "welcome");
    assert!(text(&back).contains("Restore backup"));
    let connect = super::room_support::first(tap(&handle, back.instance, "welcome/start"));
    assert_eq!(super::room_support::key_of(&connect), "connect");
    assert!(prose_starts_on_one_edge(&connect));
    let home = super::room_support::first(tap(&handle, connect.instance, "connect/continue"));
    assert_eq!(super::room_support::key_of(&home), "home");
}

#[test]
fn settings_reopens_setup_and_resumes_skipped_connections_without_requesting_access() {
    for platform in ["android", "ios"] {
        let dir = tempfile::tempdir().expect("dir");
        let handle = phone(dir.path(), "setup-in-settings");
        welcomed_home(&handle);
        let (settings, said) = settings_text(&handle, platform);
        assert!(said.contains("Your setup"));
        let opened = tap(&handle, settings.instance, "row/setup");
        assert!(opened.effects.is_empty());
        let sheet = super::room_support::first(opened);
        assert_eq!(super::room_support::key_of(&sheet), "courtyard");
        assert!(text(&sheet).contains("Skipped"));
        let resume = tap(&handle, sheet.instance, "courtyard/0/go");
        assert!(resume.effects.is_empty());
        assert!(text(&super::room_support::first(resume)).contains("Not connected"));
        let home = open(&handle, "home", true);
        assert_eq!(setup_of(&home).expect("setup").body, "Connect your apps");
    }
}

#[test]
fn settings_lists_the_connected_apps_and_offers_a_restore_and_an_export() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "courtyard-settings-apps");
    let (settings, said) = settings_text(&handle, "ios");
    for line in ["\"Connected apps\"", "\"Restore from a backup\""] {
        assert!(said.contains(line), "{line}: {said}");
    }
    for (row, page) in [
        (
            "row/restore",
            centraid_screens::custody::routes::restore().screen.as_str(),
        ),
        ("row/export", centraid_screens::shell::EXPORT),
    ] {
        let opened = tap(&handle, settings.instance, row);
        let Some(wire::shell_effect::Kind::OpenScreen(open)) = opened
            .effects
            .first()
            .and_then(|effect| effect.kind.clone())
        else {
            panic!("{opened:?}");
        };
        assert_eq!(open.route.expect("a route").screen, page);
    }
    let apps = super::room_support::first(tap(&handle, settings.instance, "row/apps"));
    let said = text(&apps);
    assert!(said.contains("title=\"Connected apps\""), "{said}");
    assert_eq!(said.matches("Not connected").count(), 6, "{said}");
    assert!(
        said.contains("#apps/location") && said.contains("Location"),
        "{said}"
    );
    assert!(
        said.contains("iPhone Contacts") && said.contains("Nothing is sent back"),
        "{said}"
    );
    assert!(prose_starts_on_one_edge(&apps));
}

#[test]
fn the_recovery_keys_row_opens_the_words_page_with_nothing_between() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "settings-recovery");
    let settings = open(&handle, "settings", true);
    let answer = tap(&handle, settings.instance, "row/recovery-key");
    let Some(wire::shell_effect::Kind::OpenScreen(shown)) = answer
        .effects
        .first()
        .and_then(|effect| effect.kind.clone())
    else {
        panic!("{answer:?}");
    };
    assert_eq!(
        shown.route.expect("a route"),
        centraid_screens::custody::routes::show()
    );
    assert!(
        answer
            .shown
            .iter()
            .all(|shown| super::room_support::key_of(shown) == "settings"),
        "no page of its own"
    );
}

#[test]
fn the_sentence_under_lock_locker_follows_the_choice() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "settings-locker-words");
    let (settings, said) = settings_text(&handle, "ios");
    assert!(said.contains("Locks when you leave the app, or"), "{said}");
    super::room_support::change_option(&handle, settings.instance, "choice/locker-lock", "minute");
    let (_, said) = settings_text(&handle, "ios");
    assert!(
        said.contains("Locks 1 minute after you leave, or"),
        "{said}"
    );
}
