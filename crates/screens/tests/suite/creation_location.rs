use super::promise_support::{
    NOW, command, last, open, phone, push, read, rendered, send, stage_bytes, tap,
};
use super::room_support::{change_moment, change_text};
use centraid_api_proto::core_v1::{
    self as wire, FollowGrant, shell_effect::Kind, shell_effect_result::Outcome,
};
use centraid_core::Handle;
use centraid_domain::{
    apps::{docs, entity, health, money, people, photos},
    read::Args,
};
use serde_json::json;

fn reply(handle: &Handle, shown: &wire::RoomShown, id: u64, result: Outcome) -> wire::RoomResponse {
    send(
        handle,
        shown,
        wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
            effect_id: id,
            outcome: Some(result),
        }),
    )
}

fn grant(grant: FollowGrant) -> Outcome {
    Outcome::Grant(wire::ShellGrant {
        grant: grant as i32,
    })
}

fn point() -> wire::ShellPosition {
    wire::ShellPosition {
        latitude: 38.72212,
        longitude: -9.13951,
        accuracy_m: 2000.0,
        measured_at_ms: NOW,
    }
}

fn request(response: &wire::RoomResponse, permission: bool) -> Option<u64> {
    let mut requests = response.effects.iter().filter_map(|effect| {
        if let Some(Kind::CurrentLocation(request)) = &effect.kind {
            assert_eq!(request.ask_permission, permission);
            Some(effect.effect_id)
        } else {
            None
        }
    });
    let one = requests.next();
    assert!(requests.next().is_none());
    one
}

fn connect(handle: &Handle, access: FollowGrant) -> wire::RoomShown {
    let apps = open(handle, "settings/apps");
    let page = last(send(handle, &apps, tap("apps/location")));
    assert!(
        rendered(&page).contains("approximate location"),
        "{}",
        rendered(&page)
    );
    let ask = send(handle, &page, tap("location/connect"));
    let id = request(&ask, true).expect("explicit consent request");
    let granted = reply(handle, &page, id, grant(access));
    assert!(request(&granted, true).is_none());
    last(granted)
}

fn write(handle: &Handle, page: &wire::RoomShown, title: &str, seq: u64) -> wire::RoomResponse {
    send(
        handle,
        page,
        wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
            selector_id: "editor".to_owned(),
            kind: Some(wire::room_canvas_event::Kind::NoteEdit(
                wire::RoomNoteEdited {
                    title: title.to_owned(),
                    seq,
                    ..Default::default()
                },
            )),
        }),
    )
}

fn new_note(handle: &Handle, title: &str) -> (wire::RoomShown, String, Option<u64>) {
    let saved = write(handle, &open(handle, "notes/new"), title, 1);
    let effect = request(&saved, false);
    let shown = last(saved);
    let id = shown
        .room
        .as_ref()
        .unwrap()
        .key
        .strip_prefix("notes/note/")
        .unwrap()
        .to_owned();
    assert!(places(handle, &id).is_empty());
    (shown, id, effect)
}

fn places(handle: &Handle, id: &str) -> Vec<(i32, i32)> {
    read(handle, &entity::CREATION_PLACE, &Args::new().text("id", id))
        .into_iter()
        .map(|place| (place.lat_e2, place.lon_e2))
        .collect()
}

#[test]
fn one_opt_in_covers_new_notes_only_and_places_are_rounded_visible_and_removable() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path(), "location-note");
    let (_, _, before) = new_note(&handle, "Before connecting");
    assert!(before.is_none());
    let granted = connect(&handle, FollowGrant::Limited);
    assert!(
        rendered(&granted).contains("Disconnect location"),
        "{}",
        rendered(&granted)
    );
    let (note, id, ask) = new_note(&handle, "Lisbon");
    let effect = ask.expect("a read without another prompt");
    reply(&handle, &note, effect, Outcome::Position(point()));
    assert_eq!(places(&handle, &id), [(3872, -914)]);
    let changed = write(&handle, &note, "Journey", 2);
    assert!(request(&changed, false).is_none());
    let settings = open(&handle, "settings/location");
    let off = last(send(&handle, &settings, tap("location/disconnect")));
    assert!(rendered(&off).contains("Connect location"));
    let key = format!("notes/note/{id}");
    let note = open(&handle, &key);
    let saved = last(send(&handle, &note, tap("header/menu/location")));
    let info = rendered(&saved);
    assert!(
        info.contains("38.72°, -9.14°") && info.contains("Approximate"),
        "{info}"
    );
    let map = send(&handle, &saved, tap("location/open"));
    assert!(
        matches!(&map.effects[0].kind, Some(Kind::OpenUrl(url)) if url.url.ends_with("38.72%2C-9.14"))
    );
    let ask = last(send(&handle, &saved, tap("location/remove")));
    let kept = last(send(&handle, &ask, tap("confirm/no")));
    assert_eq!(places(&handle, &id), [(3872, -914)]);
    let ask = last(send(&handle, &kept, tap("location/remove")));
    let removed = last(send(&handle, &ask, tap("confirm/yes")));
    assert_eq!(removed.room.as_ref().unwrap().key, key);
    assert!(places(&handle, &id).is_empty());
    assert!(!rendered(&open(&handle, &key)).contains("Location when saved"));
    reply(&handle, &note, effect, Outcome::Position(point()));
    assert!(places(&handle, &id).is_empty());
}

#[test]
fn denied_expired_and_late_answers_never_turn_location_back_on() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path(), "location-expiry");
    let refused = connect(&handle, FollowGrant::Refused);
    assert!(rendered(&refused).contains("Open Settings"));
    let (_, _, ask) = new_note(&handle, "No access");
    assert!(ask.is_none());
    connect(&handle, FollowGrant::Granted);
    let (saved, id, ask) = new_note(&handle, "Already saved");
    let settings = push(&handle, "settings/location");
    send(&handle, &settings, tap("location/disconnect"));
    connect(&handle, FollowGrant::Granted);
    reply(&handle, &saved, ask.unwrap(), Outcome::Position(point()));
    assert!(places(&handle, &id).is_empty());
    let (saved, id, ask) = new_note(&handle, "After reconnecting");
    reply(
        &handle,
        &saved,
        ask.unwrap(),
        grant(FollowGrant::Unspecified),
    );
    assert!(places(&handle, &id).is_empty());
    let (_, _, ask) = new_note(&handle, "After expiry");
    assert!(ask.is_none());
}

#[test]
fn failed_unavailable_cancelled_and_bad_fixes_leave_the_preference_alone() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path(), "location-timeout");
    connect(&handle, FollowGrant::Granted);
    for (index, outcome) in [
        Outcome::Failed(wire::ShellFailed::default()),
        grant(FollowGrant::Unavailable),
        grant(FollowGrant::Cancelled),
        Outcome::Position(wire::ShellPosition {
            measured_at_ms: NOW - 60_001,
            ..point()
        }),
        Outcome::Position(wire::ShellPosition {
            measured_at_ms: NOW + 1,
            ..point()
        }),
        Outcome::Position(wire::ShellPosition {
            latitude: 99.0,
            ..point()
        }),
        Outcome::Position(wire::ShellPosition {
            longitude: f64::NAN,
            ..point()
        }),
        Outcome::Position(wire::ShellPosition {
            accuracy_m: -1.0,
            ..point()
        }),
    ]
    .into_iter()
    .enumerate()
    {
        let (shown, id, ask) = new_note(&handle, &format!("Saved {index}"));
        reply(&handle, &shown, ask.unwrap(), outcome);
        assert!(places(&handle, &id).is_empty());
    }
    let (_, _, ask) = new_note(&handle, "Still connected");
    assert!(ask.is_some());
}

fn after_save(handle: &Handle, source: &wire::RoomShown, answer: &wire::RoomResponse) {
    let effect = request(answer, false).unwrap_or_else(|| {
        panic!(
            "No read on save from {}: {:?}",
            source.room.as_ref().unwrap().key,
            answer.shown.iter().map(rendered).collect::<Vec<_>>()
        )
    });
    let now = handle
        .with_vault(|vault| Ok(vault.clock().now_ms()))
        .unwrap();
    reply(
        handle,
        source,
        effect,
        Outcome::Position(wire::ShellPosition {
            measured_at_ms: now,
            ..point()
        }),
    );
}

#[test]
fn only_a_new_current_workout_and_expense_can_add_a_location_after_dismissal() {
    let dir = tempfile::tempdir().unwrap();
    let clock = super::promise_support::clock();
    let handle = super::promise_support::phone_at(dir.path(), "location-live", clock.clone());
    connect(&handle, FollowGrant::Granted);
    open(&handle, "health/workouts");
    let form = push(&handle, "health/workouts/new");
    clock.advance_ms(61_000);
    let answer = send(&handle, &form, tap("form/save"));
    let workouts = read(&handle, &health::WORKOUTS, &Args::new());
    assert_eq!(workouts.len(), 1);
    after_save(&handle, &form, &answer);
    assert_eq!(places(&handle, &workouts[0].id), [(3872, -914)]);
    let old = push(&handle, "health/workouts/new");
    change_moment(&handle, old.instance, "field/starts", "2026-11-26T09:59");
    let answer = send(&handle, &old, tap("form/save"));
    assert!(request(&answer, false).is_none());
    assert_eq!(read(&handle, &health::WORKOUTS, &Args::new()).len(), 2);

    command(
        &handle,
        "account.add",
        json!({"title":"Checking","type":"checking","currency":"USD"}),
        "checking",
    );
    open(&handle, "money");
    let expense = push(&handle, "money/new");
    change_text(&handle, expense.instance, "field/amount", "13.50");
    let answer = send(&handle, &expense, tap("form/save"));
    after_save(&handle, &expense, &answer);
    let purchases = read(&handle, &money::TXN_ACTIVITY, &Args::new());
    assert_eq!(purchases.len(), 1);
    assert_eq!(places(&handle, &purchases[0].id), [(3872, -914)]);
    let old = push(&handle, "money/new");
    change_text(&handle, old.instance, "field/amount", "12");
    change_moment(&handle, old.instance, "field/date", "2026-11-25");
    let answer = send(&handle, &old, tap("form/save"));
    assert!(request(&answer, false).is_none());
    assert_eq!(read(&handle, &money::TXN_ACTIVITY, &Args::new()).len(), 2);
}

#[test]
fn the_interaction_not_the_contact_gets_a_place_and_undo_still_works() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path(), "location-touch");
    connect(&handle, FollowGrant::Granted);
    let person = command(&handle, "person.add", json!({"title":"Leo Park"}), "leo")["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let key = read(
        &handle,
        &people::LABELS,
        &Args::new().text("kind", "touch_kind"),
    )
    .into_iter()
    .find(|k| k.title == "Call")
    .unwrap()
    .id;
    let page = open(&handle, &format!("person/{person}"));
    let sheet = push(&handle, &format!("person/{person}/touch-kind"));
    let saved = send(&handle, &sheet, tap(&format!("kind/{key}")));
    after_save(&handle, &sheet, &saved);
    let recent = read(&handle, &people::RECENT_TOUCHES, &Args::new());
    assert_eq!(places(&handle, &recent[0].id), [(3872, -914)]);
    assert!(places(&handle, &person).is_empty());
    send(&handle, &page, tap("status/undo"));
    assert!(read(&handle, &people::RECENT_TOUCHES, &Args::new()).is_empty());
    assert!(places(&handle, &recent[0].id).is_empty());
}

#[test]
fn checking_a_call_location_and_going_back_preserves_the_open_note_draft() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path(), "location-call-draft");
    connect(&handle, FollowGrant::Granted);
    let person = command(&handle, "person.add", json!({"title":"Sage Vale"}), "sage")["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let key = read(
        &handle,
        &people::LABELS,
        &Args::new().text("kind", "touch_kind"),
    )
    .into_iter()
    .find(|k| k.title == "Call")
    .unwrap()
    .id;
    open(&handle, &format!("person/{person}"));
    let sheet = push(&handle, &format!("person/{person}/touch-kind"));
    let saved = send(&handle, &sheet, tap(&format!("kind/{key}")));
    after_save(&handle, &sheet, &saved);
    let touch = &read(&handle, &people::RECENT_TOUCHES, &Args::new())[0].id;
    let page = open(&handle, &format!("person/{person}"));
    let row = tap(&format!("with/{touch}"));
    let form = last(send(&handle, &page, row.clone()));
    let draft = last(send(
        &handle,
        &form,
        super::promise_support::text_change("field/note", 1, "Keep my draft"),
    ));
    let location = last(send(&handle, &draft, tap("touch/location")));
    assert!(rendered(&location).contains("38.72°, -9.14°"));
    let returned = last(send(&handle, &location, tap("back")));
    assert_eq!(returned.instance, form.instance);
    assert!(rendered(&returned).contains("Keep my draft"));
    let page = last(send(&handle, &returned, tap("form/save")));
    assert!(rendered(&last(send(&handle, &page, row))).contains("Keep my draft"));
}

fn pick(
    handle: &Handle,
    page: &wire::RoomShown,
    selector: &str,
    name: &str,
    mime: &str,
) -> wire::RoomResponse {
    let asked = send(handle, page, tap(selector));
    let effect = asked
        .effects
        .iter()
        .find(|effect| {
            matches!(
                effect.kind,
                Some(Kind::ScanDocument(_) | Kind::PickFile(_) | Kind::PickPhoto(_))
            )
        })
        .expect("picker");
    let item = wire::ShellPickedItem {
        name: name.to_owned(),
        media_type: mime.to_owned(),
        size: name.len() as u64,
        stage_handle: Some(stage_bytes(handle, mime, name.as_bytes())),
        ..Default::default()
    };
    reply(
        handle,
        page,
        effect.effect_id,
        Outcome::Picked(wire::ShellPicked { items: vec![item] }),
    )
}

#[test]
fn scanned_pdfs_and_camera_shots_but_not_chosen_or_duplicate_files() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path(), "location-capture");
    connect(&handle, FollowGrant::Granted);
    let docs = open(&handle, "docs");
    let add = last(send(&handle, &docs, tap("header/add")));
    let scan = pick(&handle, &add, "add/scan", "scan.pdf", "application/pdf");
    after_save(&handle, &add, &scan);
    let pages = read(&handle, &docs::TOP_LEVEL, &Args::new());
    assert_eq!(places(&handle, &pages[0].id), [(3872, -914)]);
    let add = last(send(&handle, &docs, tap("header/add")));
    let file = pick(&handle, &add, "add/file", "file.pdf", "application/pdf");
    assert!(request(&file, false).is_none());
    assert_eq!(read(&handle, &docs::TOP_LEVEL, &Args::new()).len(), 2);

    let photos = open(&handle, "photos");
    let snap = pick(&handle, &photos, "add/camera", "live.jpg", "image/jpeg");
    after_save(&handle, &photos, &snap);
    let images = read(&handle, &photos::LIBRARY, &Args::new());
    assert_eq!(places(&handle, &images[0].id), [(3872, -914)]);
    let file = pick(&handle, &photos, "add/picture", "picked.jpg", "image/jpeg");
    assert!(request(&file, false).is_none());
    let same = pick(&handle, &photos, "add/camera", "picked.jpg", "image/jpeg");
    assert!(request(&same, false).is_none());
    assert_eq!(read(&handle, &photos::LIBRARY, &Args::new()).len(), 2);
}

#[test]
fn opening_location_from_apps_routes_the_permission_answer_to_the_new_page() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path(), "location-navigation");
    connect(&handle, FollowGrant::Granted);
    let apps = open(&handle, "settings/apps");
    let response = send(&handle, &apps, tap("apps/location"));
    let effect = response.effects.iter().find(|effect| {
        matches!(effect.kind.as_ref(), Some(Kind::PermissionStatus(check)) if check.kind == "location")
    }).expect("the new page checks the existing grant").effect_id;
    let page = last(response);
    assert_ne!(apps.instance, page.instance);
    let update = last(reply(&handle, &apps, effect, grant(FollowGrant::Refused)));
    assert_eq!(update.instance, page.instance);
    assert!(rendered(&update).contains("Connect location"));
    assert!(rendered(&open(&handle, "settings/apps")).contains("Not connected"));
    assert!(new_note(&handle, "After settings").2.is_none());
}

#[test]
fn a_grant_check_cannot_prompt_or_cancel_a_fresh_connection() {
    use super::promise_support::call;
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path(), "location-status");
    connect(&handle, FollowGrant::Granted);
    let check = || {
        let response = call(
            &handle,
            wire::room_request::Kind::Open(wire::RoomOpen {
                key: "settings/location".to_owned(),
                tab: "home".to_owned(),
                root: true,
                ..Default::default()
            }),
        );
        assert!(request(&response, false).is_none());
        let id = response
            .effects
            .iter()
            .find_map(|effect| match &effect.kind {
                Some(Kind::PermissionStatus(status)) if status.kind == "location" => {
                    Some(effect.effect_id)
                }
                _ => None,
            })
            .unwrap();
        (last(response), id)
    };
    let (page, effect) = check();
    let still_on = last(reply(
        &handle,
        &page,
        effect,
        grant(FollowGrant::Unavailable),
    ));
    assert!(rendered(&still_on).contains("Disconnect location"));
    let (page, prior) = check();
    let off = last(send(&handle, &page, tap("location/disconnect")));
    let again = send(&handle, &off, tap("location/connect"));
    let ask = request(&again, true).unwrap();
    assert!(request(&send(&handle, &off, tap("location/connect")), true).is_none());
    reply(&handle, &off, ask, grant(FollowGrant::Granted));
    reply(&handle, &off, prior, grant(FollowGrant::Refused));
    let (page, effect) = check();
    let off = last(reply(
        &handle,
        &page,
        effect,
        grant(FollowGrant::Restricted),
    ));
    assert!(rendered(&off).contains("Connect location"));
    assert!(new_note(&handle, "After revocation").2.is_none());
}

#[test]
fn a_suspended_lookup_cannot_return_a_location_and_saved_choices_survive_restart() {
    use super::promise_support::{bare_phone, call};
    use wire::room_lifecycle::Phase;
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path(), "location-life");
    connect(&handle, FollowGrant::Granted);
    let (note, id, effect) = new_note(&handle, "Just written");
    for phase in [Phase::Background, Phase::Foreground] {
        let response = call(
            &handle,
            wire::room_request::Kind::Lifecycle(wire::RoomLifecycle {
                phase: phase as i32,
                ..Default::default()
            }),
        );
        assert!(request(&response, false).is_none());
    }
    reply(&handle, &note, effect.unwrap(), Outcome::Position(point()));
    assert!(places(&handle, &id).is_empty());
    let (note, id, effect) = new_note(&handle, "After foreground");
    reply(&handle, &note, effect.unwrap(), Outcome::Position(point()));
    handle.close();
    let handle = bare_phone(dir.path(), "location-life2");
    centraid_screens::attach(&handle);
    assert_eq!(places(&handle, &id), [(3872, -914)]);
    let settings = open(&handle, "settings/location");
    assert!(rendered(&settings).contains("Disconnect location"));
    send(&handle, &settings, tap("location/disconnect"));
    let note = open(&handle, &format!("notes/note/{id}"));
    let page = last(send(&handle, &note, tap("header/menu/location")));
    let remove = last(send(&handle, &page, tap("location/remove")));
    send(&handle, &remove, tap("confirm/yes"));
    handle.close();
    let handle = bare_phone(dir.path(), "location-life3");
    centraid_screens::attach(&handle);
    assert!(places(&handle, &id).is_empty());
    assert!(new_note(&handle, "After disconnect").2.is_none());
}

#[test]
fn prior_journals_resumed_drafts_and_workouts_open_at_midnight_stay_unplaced() {
    use super::promise_support::{clock, phone_at, text_change};
    let dir = tempfile::tempdir().unwrap();
    let time = clock();
    let handle = phone_at(dir.path(), "location-day", time.clone());
    connect(&handle, FollowGrant::Granted);
    open(&handle, "notes/journal");
    let today = "notes/new/journal/2026-11-26";
    for (route, resume) in [
        ("notes/new/journal/2026-11-20", false),
        (today, true),
        (today, false),
    ] {
        let form = push(&handle, route);
        send(&handle, &form, text_change("field/entry", 1, "A long walk"));
        let form = if resume {
            send(&handle, &form, tap("back"));
            push(&handle, route)
        } else {
            form
        };
        let saved = send(&handle, &form, tap("form/save"));
        assert_eq!(request(&saved, false).is_some(), route == today && !resume);
    }
    assert_eq!(
        read(
            &handle,
            &centraid_domain::apps::notes::JOURNAL,
            &Args::new()
        )
        .len(),
        3
    );
    time.set_ms(NOW + 14 * 3_600_000 - 1);
    open(&handle, "health/workouts");
    let form = push(&handle, "health/workouts/new");
    time.advance_ms(2);
    let answer = send(&handle, &form, tap("form/save"));
    assert!(request(&answer, false).is_none());
    assert_eq!(read(&handle, &health::WORKOUTS, &Args::new()).len(), 1);
}
