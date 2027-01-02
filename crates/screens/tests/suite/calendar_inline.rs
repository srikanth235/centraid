//! Calendar's detail editor only changes the member's own one-off events.

use centraid_api_proto::core_v1::{self as wire, RoomAutosavePhase as Phase, RoomShown};
use centraid_core::Handle;
use centraid_domain::apps::{calendar, entity, notes};
use centraid_domain::read::Args;
use serde_json::{Value, json};

use crate::promise_support::{command, last, open, phone, read, rendered, send, tap, text_change};
use crate::room_support::{change_moment, key_of, status_of};

fn event(h: &Handle, key: &str, fields: Value) -> String {
    let mut row = json!({"title":"Walk","starts":"2027-01-02T10:00","timing":"floating"});
    row.as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    command(h, "event.add", row, key)["id"]
        .as_str()
        .expect("event")
        .to_owned()
}

fn one(h: &Handle, id: &str) -> calendar::EventDetail {
    read(h, &calendar::BY_ID, &Args::new().text("id", id)).remove(0)
}

fn end_field(shown: &RoomShown) -> &wire::RoomMoment {
    blocks(shown)
        .iter()
        .find_map(|block| {
            let wire::room_block::Kind::Form(form) = block.kind.as_ref()? else {
                return None;
            };
            let field = form.fields.iter().find(|f| f.selector_id == "field/ends")?;
            match field.input.as_ref()? {
                wire::room_field::Input::Moment(moment) => Some(moment),
                _ => None,
            }
        })
        .unwrap_or_else(|| panic!("missing end picker on {}", rendered(shown)))
}

fn suggested_end(shown: &RoomShown) -> &str {
    let end = end_field(shown);
    assert!(end.value.is_empty(), "{}", rendered(shown));
    assert!(end.day_label.is_empty() && end.time_label.is_empty());
    assert_eq!(end.display, "Set end");
    &end.suggested_value
}

#[test]
fn an_end_is_suggested_without_being_saved_and_can_be_removed_again() {
    let dir = tempfile::tempdir().expect("tempdir");
    let h = phone(dir.path(), "optional-end");
    let id = event(&h, "walk", json!({}));
    let route = format!("calendar/event/{id}/edit");
    let mut expected = one(&h, &id);
    assert_eq!(expected.ends, None);
    let form = open(&h, &route);
    assert_eq!(suggested_end(&form), "2027-01-02T11:00");
    assert_eq!(one(&h, &id), expected);
    send(&h, &form, text_change("field/title", 1, "Walk home"));
    send(&h, &form, tap("form/save"));
    expected.title = "Walk home".to_owned();
    assert_eq!(one(&h, &id), expected);

    let form = open(&h, &route);
    let selected = last(change_moment(
        &h,
        form.instance,
        "field/ends",
        suggested_end(&form),
    ));
    assert_eq!(end_field(&selected).value, "2027-01-02T11:00");
    assert!(end_field(&selected).suggested_value.is_empty());
    assert!(end_field(&selected).clearable);
    assert_eq!(one(&h, &id), expected);
    let cleared = last(change_moment(&h, form.instance, "field/ends", ""));
    assert_eq!(suggested_end(&cleared), "2027-01-02T11:00");
    assert_eq!(one(&h, &id), expected);
    send(&h, &cleared, tap("form/save"));
    assert_eq!(one(&h, &id), expected);

    let form = open(&h, &route);
    let selected = last(change_moment(
        &h,
        form.instance,
        "field/ends",
        suggested_end(&form),
    ));
    send(&h, &selected, tap("form/save"));
    expected.ends = Some("2027-01-02T11:00".to_owned());
    assert_eq!(one(&h, &id), expected);

    let form = open(&h, &route);
    assert_eq!(end_field(&form).value, "2027-01-02T11:00");
    assert!(end_field(&form).clearable);
    let cleared = last(change_moment(&h, form.instance, "field/ends", ""));
    assert_eq!(suggested_end(&cleared), "2027-01-02T11:00");
    assert_eq!(one(&h, &id), expected);
    send(&h, &cleared, tap("form/save"));
    expected.ends = None;
    assert_eq!(one(&h, &id), expected);
    assert_eq!(suggested_end(&open(&h, &route)), "2027-01-02T11:00");
}

#[test]
fn moving_the_start_recomputes_the_suggestion_without_adding_an_end() {
    let dir = tempfile::tempdir().expect("tempdir");
    let h = phone(dir.path(), "moving-start");
    let id = event(&h, "late", json!({}));
    let route = format!("calendar/event/{id}/edit");
    let form = open(&h, &route);
    let changed = last(change_moment(
        &h,
        form.instance,
        "field/starts",
        "2027-12-31T23:35",
    ));
    assert_eq!(suggested_end(&changed), "2028-01-01T00:35");
    send(&h, &changed, tap("form/save"));
    let saved = one(&h, &id);
    assert_eq!(saved.starts, "2027-12-31T23:35");
    assert_eq!(saved.ends, None);
    assert_eq!(suggested_end(&open(&h, &route)), "2028-01-01T00:35");
}

#[test]
fn an_all_day_end_is_inclusive_and_zoned_ends_are_an_elapsed_hour_later() {
    let dir = tempfile::tempdir().expect("tempdir");
    let h = phone(dir.path(), "end-clocks");
    for (key, fields, wall, saved) in [
        (
            "day",
            json!({"starts":"2028-02-29","timing":"all-day"}),
            "2028-02-29",
            "2028-02-29",
        ),
        (
            "gap",
            json!({"starts":"2027-03-14T06:30:00.000Z","timing":"zoned","zone":"America/New_York"}),
            "2027-03-14T03:30",
            "2027-03-14T07:30:00.000Z",
        ),
        (
            "fold",
            json!({"starts":"2027-11-07T05:45:00.000Z","timing":"zoned","zone":"America/New_York"}),
            "2027-11-07T01:45",
            "2027-11-07T06:45:00.000Z",
        ),
    ] {
        let id = event(&h, key, fields);
        let mut expected = one(&h, &id);
        let route = format!("calendar/event/{id}/edit");
        let form = open(&h, &route);
        assert_eq!(suggested_end(&form), wall, "{key}");
        let picked = last(change_moment(&h, form.instance, "field/ends", wall));
        send(&h, &picked, tap("form/save"));
        expected.ends = Some(saved.to_owned());
        assert_eq!(one(&h, &id), expected, "{key}");
        assert_eq!(end_field(&open(&h, &route)).value, wall);
    }
}

#[test]
fn setting_an_end_for_one_occurrence_does_not_add_an_end_to_the_series() {
    let dir = tempfile::tempdir().expect("tempdir");
    let h = phone(dir.path(), "end-once");
    let id = event(
        &h,
        "night",
        json!({
            "starts":"2027-01-02T23:35:00.000Z","timing":"zoned","zone":"UTC","rule":"FREQ=WEEKLY"
        }),
    );
    let series = one(&h, &id);
    let key = "2027-01-09T23:35:00";
    let route = format!("calendar/event/{id}/occurrence/{key}/edit");
    let form = open(&h, &route);
    let overrides = || {
        read(
            &h,
            &calendar::OCCURRENCE_BY_KEY,
            &Args::new()
                .text("series_id", &id)
                .text("original_start", key),
        )
    };
    assert_eq!(suggested_end(&form), "2027-01-10T00:35");
    let picked = last(change_moment(
        &h,
        form.instance,
        "field/ends",
        suggested_end(&form),
    ));
    assert!(overrides().is_empty());
    send(&h, &picked, tap("form/save"));
    let rows = overrides();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].starts.as_deref(), Some("2027-01-09T23:35:00.000Z"));
    assert_eq!(rows[0].ends.as_deref(), Some("2027-01-10T00:35:00.000Z"));
    assert_eq!(one(&h, &id), series);

    let form = open(&h, &route);
    assert!(end_field(&form).clearable);
    let cleared = last(change_moment(&h, form.instance, "field/ends", ""));
    assert_eq!(suggested_end(&cleared), "2027-01-10T00:35");
    send(&h, &cleared, tap("form/save"));
    assert_eq!(suggested_end(&open(&h, &route)), "2027-01-10T00:35");
    assert_eq!(one(&h, &id), series);
}

#[test]
fn title_only_save_keeps_both_instants_across_the_repeated_hour() {
    let dir = tempfile::tempdir().expect("tempdir");
    let h = phone(dir.path(), "fall-back-title");
    let id = event(
        &h,
        "ride",
        json!({
            "starts":"2027-11-07T05:45:10.123Z", "ends":"2027-11-07T06:30:10.123Z",
            "zone":"America/New_York", "timing":"zoned"
        }),
    );
    let mut expected = one(&h, &id);
    let form = open(&h, &format!("calendar/event/{id}/edit"));
    let drawn = rendered(&form);
    assert!(
        drawn.contains("T01:45") && drawn.contains("T01:30"),
        "{drawn}"
    );
    send(&h, &form, text_change("field/title", 1, "Night train"));
    send(&h, &form, tap("form/save"));
    expected.title = "Night train".to_owned();
    assert_eq!(one(&h, &id), expected);
}

#[test]
fn changing_one_link_keeps_the_occurrence_across_the_repeated_hour() {
    let dir = tempfile::tempdir().expect("tempdir");
    let h = phone(dir.path(), "fall-back-link");
    let id = event(
        &h,
        "weekly",
        json!({
            "starts":"2027-10-31T05:45:00.000Z", "ends":"2027-10-31T06:30:00.000Z",
            "zone":"America/New_York", "timing":"zoned", "rule":"FREQ=WEEKLY"
        }),
    );
    let key = "2027-11-07T01:45:00";
    let form = open(&h, &format!("calendar/event/{id}/occurrence/{key}/edit"));
    assert!(!end_field(&form).clearable);
    let drawn = rendered(&form);
    assert!(
        drawn.contains("T01:45") && drawn.contains("T01:30"),
        "{drawn}"
    );
    let link = "https://meet.example/ride";
    send(&h, &form, text_change("field/join", 1, link));
    send(&h, &form, tap("form/save"));
    let rows = read(
        &h,
        &calendar::OCCURRENCE_BY_KEY,
        &Args::new()
            .text("series_id", &id)
            .text("original_start", key),
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].conference_url.as_deref(), Some(link));
    assert_eq!(rows[0].starts.as_deref(), Some("2027-11-07T05:45:00.000Z"));
    assert_eq!(rows[0].ends.as_deref(), Some("2027-11-07T06:30:00.000Z"));
}

#[test]
fn event_and_occurrence_editors_identify_the_clock_when_it_differs_from_the_phone() {
    let dir = tempfile::tempdir().expect("tempdir");
    let h = phone(dir.path(), "event-clock");
    let edit = |key: String, local: &str| {
        rendered(&last(crate::room_support::room_call(
            &h,
            wire::room_request::Kind::Open(wire::RoomOpen {
                key,
                tab: "home".to_owned(),
                root: true,
                time_zone: local.to_owned(),
                ..Default::default()
            }),
        )))
    };
    let fields = json!({
        "starts":"2027-04-01T20:45:00.000Z", "ends":"2027-04-01T21:30:00.000Z",
        "timing":"zoned", "zone":"UTC"
    });
    let utc = event(&h, "utc", fields.clone());
    let editor = format!("calendar/event/{utc}/edit");
    let away = edit(editor.clone(), "Asia/Kolkata");
    for phrase in [
        "Starts (UTC)",
        "Ends (UTC)",
        "2027-04-01T20:45",
        "2027-04-01T21:30",
    ] {
        assert!(away.contains(phrase), "{away}");
    }
    for zone in ["UTC", "Etc/UTC"] {
        let home = edit(editor.clone(), zone);
        assert!(home.contains("Starts") && !home.contains("(UTC)"), "{home}");
    }
    let mut weekly = fields;
    weekly["zone"] = json!("America/New_York");
    weekly["rule"] = json!("FREQ=WEEKLY");
    let series = event(&h, "weekly", weekly);
    let day = edit(
        format!("calendar/event/{series}/occurrence/2027-04-08T16:45:00/edit"),
        "Asia/Kolkata",
    );
    assert!(
        day.contains("Starts (New York)") && day.contains("Ends (New York)"),
        "{day}"
    );
    for (key, fields) in [
        ("floating", json!({})),
        (
            "day",
            json!({"timing":"all-day","starts":"2027-04-01","ends":"2027-04-02"}),
        ),
    ] {
        let id = event(&h, key, fields);
        let page = edit(format!("calendar/event/{id}/edit"), "Asia/Kolkata");
        assert!(
            page.contains("Starts") && !page.contains("Starts ("),
            "{page}"
        );
    }
}

fn page(h: &Handle, id: &str) -> RoomShown {
    open(h, &format!("calendar/event/{id}"))
}

fn blocks(shown: &RoomShown) -> &[wire::RoomBlock] {
    let Some(wire::room::State::Ready(ready)) = &shown.room.as_ref().expect("room").state else {
        panic!("expected detail {}", rendered(shown))
    };
    &ready.blocks
}

fn hero(shown: &RoomShown) -> &wire::RoomHero {
    blocks(shown)
        .iter()
        .find_map(|b| match &b.kind {
            Some(wire::room_block::Kind::Hero(hero)) => Some(hero),
            _ => None,
        })
        .expect("hero")
}

fn facts(shown: &RoomShown) -> &[wire::RoomFact] {
    blocks(shown)
        .iter()
        .find_map(|b| match &b.kind {
            Some(wire::room_block::Kind::Facts(facts)) => Some(facts.facts.as_slice()),
            _ => None,
        })
        .expect("facts")
}

fn control<'a>(shown: &'a RoomShown, key: &str) -> &'a wire::RoomInlineText {
    let hero = hero(shown);
    hero.title_edit
        .as_deref()
        .into_iter()
        .chain(hero.body_edit.as_deref())
        .chain(facts(shown).iter().flat_map(|fact| &fact.edit))
        .find(|c| {
            c.field.as_ref().is_some_and(|field| {
                field
                    .selector_id
                    .starts_with(&format!("field/inline/{key}/"))
            })
        })
        .unwrap_or_else(|| panic!("missing {key} on {}", key_of(shown)))
}

fn field(shown: &RoomShown, key: &str, seq: u64, value: &str) -> wire::room_event::Kind {
    let control = control(shown, key);
    text_change(
        &control.field.as_ref().expect("field").selector_id,
        seq,
        value,
    )
}

fn finish(h: &Handle, shown: &RoomShown, key: &str) -> RoomShown {
    last(send(h, shown, tap(&control(shown, key).finish_selector_id)))
}

fn assert_form_only(h: &Handle, shown: &RoomShown) {
    assert!(hero(shown).title_edit.is_none());
    assert!(hero(shown).body_edit.is_none());
    assert!(facts(shown).iter().all(|fact| fact.edit.is_none()));
    for key in ["title", "location", "description"] {
        assert!(
            send(
                h,
                shown,
                text_change(&format!("field/inline/{key}/0"), 1, "Forged")
            )
            .shown
            .is_empty()
        );
    }
    let id = key_of(shown).split('/').nth(2).expect("event route");
    let revision = read(h, &entity::REVISION_HEAD, &Args::new().text("id", id))[0].seq;
    let refused = h
        .command(
            "event.edit",
            &json!({"id":id,"inline":true,"expected_rev":revision,"title":"Forbidden"}),
            &format!("inline-{}", key_of(shown)),
        )
        .expect("guard");
    assert_eq!(refused.status, centraid_vault::CommandStatus::Failed);
    let form = last(send(h, shown, tap("key/edit")));
    assert_eq!(key_of(&form), format!("{}/edit", key_of(shown)));
    assert!(
        blocks(&form)
            .iter()
            .any(|b| matches!(&b.kind, Some(wire::room_block::Kind::Form(_))))
    );
}

#[test]
fn changing_a_title_or_location_undoes_one_field_and_keeps_every_other_event_detail() {
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "calendar-inline");
    let id = event(
        &h,
        "walk",
        json!({
            "title":"Walk",
            "starts":"2027-01-02T10:10:32.194Z","ends":"2027-01-02T11:20:01.095Z",
            "timing":"zoned","zone":"Asia/Kolkata","description":"Plan\nBring water",
            "location":"Park","lat":12.0,"lon":77.0,"travel_min": 20,"busy":false,
            "conference_url":"https://meet.example/start","url":"https://info.example/walk",
            "attachments":[{"url":"https://info.example/map","title":"Map"}],"reminders":[60,10]
        }),
    );
    let args = Args::new().text("event_id", &id);
    let before = one(&h, &id);
    let alerts = read(&h, &calendar::REMINDERS, &args);
    let links = read(&h, &calendar::ATTACHMENTS, &args);
    assert_eq!((alerts.len(), links.len()), (2, 1));
    for (key, value) in [
        ("title", "Friday #trail 9am"),
        ("location", "Near the gate"),
        ("location", "  "),
        ("title", "   "),
    ] {
        let shown = page(&h, &id);
        assert!(hero(&shown).body_edit.is_some());
        assert!(
            facts(&shown)
                .iter()
                .any(|fact| fact.value == "https://meet.example/start"
                    && !fact.open_selector_id.is_empty()
                    && fact.edit.is_none())
        );
        let typed = last(send(&h, &shown, field(&shown, key, 1, value)));
        assert_eq!(one(&h, &id), before);
        let saved = finish(&h, &typed, key);
        let mut expected = before.clone();
        match key {
            "title" if value.trim().is_empty() => {
                assert_eq!(hero(&saved).title, "Walk");
                assert_eq!(one(&h, &id), before);
                continue;
            }
            "title" => expected.title = value.to_owned(),
            _ => {
                expected.location = (!value.trim().is_empty()).then(|| value.to_owned());
                expected.lat = None;
                expected.lon = None;
                expected.place_id = None;
            }
        }
        assert_eq!(one(&h, &id), expected);
        assert!(read(&h, &notes::NOTE_TAGS, &Args::new().text("id", &id)).is_empty());
        assert_eq!(read(&h, &calendar::REMINDERS, &args), alerts);
        assert_eq!(read(&h, &calendar::ATTACHMENTS, &args), links);
        assert_eq!(
            status_of(&saved).expect("undo").action_selector_id,
            "status/undo"
        );
        let undone = last(send(&h, &saved, tap("status/undo")));
        assert_eq!(undone.instance, shown.instance);
        assert_eq!(one(&h, &id), before);
    }
}

#[test]
fn new_event_notes_keep_their_place_until_finished_and_flush_before_the_next_change() {
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "calendar-inline-notes");
    let id = event(
        &h,
        "walk",
        json!({"timing":"all-day","starts":"2027-02-15","ends":"2027-02-16"}),
    );
    let shown = page(&h, &id);
    let add = control(&shown, "description");
    assert_eq!(add.field.as_ref().unwrap().hint, "Add notes");
    assert_eq!(facts(&shown).last().unwrap().edit.as_ref(), Some(add));
    let typed = last(send(
        &h,
        &shown,
        field(&shown, "description", 1, "First line"),
    ));
    assert!(one(&h, &id).description.is_none());
    let autosaved = last(send(&h, &typed, tap(&add.autosave_selector_id)));
    let still = control(&autosaved, "description");
    assert_eq!(still.autosave.as_ref().unwrap().phase, Phase::Saved as i32);
    assert_eq!(facts(&autosaved).last().unwrap().edit.as_ref(), Some(still));
    assert_eq!(one(&h, &id).description.as_deref(), Some("First line"));
    let draft = "First line\nUpdated";
    let next = last(send(
        &h,
        &autosaved,
        field(&autosaved, "description", 2, draft),
    ));
    let location = last(send(&h, &next, field(&next, "location", 1, "East gate")));
    assert_eq!(one(&h, &id).description.as_deref(), Some(draft));
    assert!(hero(&location).body_edit.is_some());
    let saved = finish(&h, &location, "location");
    assert_eq!(one(&h, &id).location.as_deref(), Some("East gate"));
    let undone = last(send(&h, &saved, tap("status/undo")));
    assert!(one(&h, &id).location.is_none());
    assert_eq!(one(&h, &id).description.as_deref(), Some(draft));
    let clearing = last(send(&h, &undone, field(&undone, "description", 3, " ")));
    let form = last(send(&h, &clearing, tap("key/edit")));
    assert_eq!(key_of(&form), format!("calendar/event/{id}/edit"));
    assert!(one(&h, &id).description.is_none());
    assert_eq!(one(&h, &id).ends.as_deref(), Some("2027-02-16"));
}

#[test]
fn only_a_members_own_solo_event_can_be_changed_inline() {
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "calendar-inline-solo");
    let me = &read(&h, &entity::VAULT_INFO, &Args::new())[0].self_id;
    let other = command(&h, "person.add", json!({"title":"Alex"}), "other");
    let own = command(
        &h,
        "container.add",
        json!({"kind":"calendar","title":"Personal"}),
        "calendar",
    );
    let solo = event(
        &h,
        "solo",
        json!({"parent_id":own["id"],"guests":[{"person_id":me,"organizer":true}]}),
    );
    let shown = page(&h, &solo);
    let before = read(&h, &calendar::GUESTS, &Args::new().text("event_id", &solo));
    let typed = last(send(
        &h,
        &shown,
        field(&shown, "title", 1, "Afternoon walk"),
    ));
    finish(&h, &typed, "title");
    assert_eq!(one(&h, &solo).title, "Afternoon walk");
    assert_eq!(
        read(&h, &calendar::GUESTS, &Args::new().text("event_id", &solo)),
        before
    );
    for (key, fields) in [
        ("me invited", json!({"guests":[{"person_id":me}]})),
        ("guest", json!({"guests":[{"address":"guest@example.org"}]})),
        (
            "other host",
            json!({"guests":[{"person_id":other["id"],"organizer":true}]}),
        ),
        (
            "unknown host",
            json!({"guests":[{"address":"host@example.org","organizer":true}]}),
        ),
        (
            "I invited",
            json!({"guests":[{"person_id":me,"organizer":true},{"person_id":other["id"]}]}),
        ),
        ("cancelled", json!({"status":"cancelled"})),
        ("series", json!({"rule":"FREQ=WEEKLY"})),
    ] {
        let id = event(&h, key, fields);
        let before = one(&h, &id);
        assert_form_only(&h, &page(&h, &id));
        if key == "series" {
            for day in ["2027-01-02T10:00", "2027-01-09T10:00"] {
                assert_form_only(
                    &h,
                    &open(&h, &format!("calendar/event/{id}/occurrence/{day}")),
                );
            }
        }
        assert_eq!(one(&h, &id), before);
    }
}

fn refresh_event(h: &Handle, key: &str, fields: Value) -> (String, String) {
    command(
        h,
        "follow.calendar",
        json!({
            "origin":{"ref":"calendar:phone","label":"Phone","device_id":"phone"},
            "records":[{"external_id":"shared","device_id":"phone","fields":fields}],
            "complete":true
        }),
        key,
    );
    let origin = read(
        h,
        &entity::ORIGIN_CURSOR,
        &Args::new()
            .text("system", "calendar")
            .text("ref", "calendar:phone"),
    )
    .remove(0);
    let source = read(
        h,
        &entity::SOURCE_ENTITY,
        &Args::new()
            .text("origin", &origin.id)
            .text("external_id", "shared"),
    )
    .remove(0);
    (source.entity_id, origin.fills.expect("phone calendar"))
}

#[test]
fn calendar_refresh_keeps_a_local_end_or_clear_while_updating_an_untouched_location() {
    for clear in [false, true] {
        let dir = tempfile::tempdir().expect("dir");
        let h = phone(dir.path(), "calendar-local-end");
        let refresh = |version: u32| {
            let mut fields = json!({
                "title":"Walk", "starts":"2027-05-11T12:00", "timing":"floating",
                "location": format!("Room {version}")
            });
            if clear || version > 1 {
                fields["ends"] = json!(format!("2027-05-11T{:02}:00", 13 + version));
            }
            refresh_event(&h, &format!("read-{version}"), fields).0
        };
        let id = refresh(1);
        assert_eq!(one(&h, &id).ends.is_some(), clear);
        let form = open(&h, &format!("calendar/event/{id}/edit"));
        let value = if clear {
            None
        } else {
            Some("2027-05-11T13:00")
        };
        let changed = last(change_moment(
            &h,
            form.instance,
            "field/ends",
            value.unwrap_or_default(),
        ));
        send(&h, &changed, tap("form/save"));
        assert_eq!(one(&h, &id).ends.as_deref(), value);
        for version in 2..=4 {
            assert_eq!(refresh(version), id);
            let saved = one(&h, &id);
            assert_eq!(saved.location, Some(format!("Room {version}")));
            assert_eq!(saved.ends.as_deref(), value);
        }
    }
}

#[test]
fn imports_phone_events_and_local_events_in_followed_calendars_keep_the_full_form() {
    let dir = tempfile::tempdir().expect("dir");
    let h = phone(dir.path(), "calendar-inline-source");
    let imported = command(
        &h,
        "event.import_ics",
        json!({
            "arrived_via":"ics","arrived_label":"trip.ics",
            "events":[{"uid":"one","title":"Trip","starts":"2027-01-01T09:00","timing":"floating"}]
        }),
        "ics",
    );
    let id = imported["created_items"][0]["id"].as_str().unwrap();
    assert_form_only(&h, &page(&h, id));
    let (source, calendar) = refresh_event(
        &h,
        "follow",
        json!({"title":"Public holiday","starts":"2027-01-02T09:00","timing":"floating"}),
    );
    assert_form_only(&h, &page(&h, &source));
    let id = event(&h, "local", json!({"parent_id":calendar}));
    assert_form_only(&h, &page(&h, &id));
}

#[test]
fn failed_event_notes_keep_the_draft_and_a_stale_title_never_overwrites_a_newer_record() {
    for key in ["title", "location", "description"] {
        let dir = tempfile::tempdir().expect("dir");
        let h = phone(dir.path(), "calendar-inline-stale");
        let id = event(&h, key, json!({"description":"Plan"}));
        let shown = page(&h, &id);
        let typed = last(send(&h, &shown, field(&shown, key, 1, "Mine")));
        command(
            &h,
            "event.edit",
            json!({"id":id,"title":"Their change"}),
            &format!("other-{key}"),
        );
        let failed = finish(&h, &typed, key);
        assert!(status_of(&failed).is_some_and(|status| status.refused));
        let control = control(&failed, key);
        let line = control.autosave.as_ref().expect("retry");
        assert_eq!(line.phase, Phase::Refused as i32);
        let Some(wire::room_field::Input::Text(text)) = &control.field.as_ref().unwrap().input
        else {
            panic!("text")
        };
        assert_eq!(text.value, "Mine");
        let retry = last(send(&h, &failed, tap(&line.reload_selector_id)));
        assert!(status_of(&retry).is_some_and(|status| status.refused));
        assert_eq!(one(&h, &id).title, "Their change");
        assert_eq!(one(&h, &id).description.as_deref(), Some("Plan"));
        assert!(one(&h, &id).location.is_none());
    }
}

#[test]
fn losing_eligibility_refuses_an_open_edit_and_keeps_the_draft_while_discard_is_optional() {
    for (change, key, action) in [
        ("guest", "description", "autosave"),
        ("repeat", "title", "finish"),
        ("calendar", "description", "autosave"),
        ("calendar", "location", "finish"),
        ("calendar", "title", "key/edit"),
        ("cancel", "description", "menu/tag"),
    ] {
        let dir = tempfile::tempdir().expect("dir");
        let h = phone(dir.path(), change);
        let cal = command(
            &h,
            "container.add",
            json!({"kind":"calendar","title":"Personal"}),
            "calendar",
        );
        let id = event(&h, "solo", json!({"parent_id":cal["id"]}));
        let shown = page(&h, &id);
        let typed = last(send(&h, &shown, field(&shown, key, 1, "Keep my draft")));
        let revision = || {
            read(&h, &entity::REVISION_HEAD, &Args::new().text("id", &id))
                .remove(0)
                .seq
        };
        let before = revision();
        match change {
            "guest" => command(
                &h,
                "event.add_guest",
                json!({"id":id,"address":"guest@example.org"}),
                "invite",
            ),
            "repeat" => command(
                &h,
                "event.edit",
                json!({"id":id,"rule":"FREQ=WEEKLY"}),
                "repeat",
            ),
            "calendar" => command(
                &h,
                "follow.calendar",
                json!({"origin":{"ref":"phone-calendar-1","label":"Phone Calendar","fills":cal["id"],"device_id":"phone"},"records":[], "complete":false}),
                "follow",
            ),
            _ => command(&h, "event.cancel", json!({"id":id}), "cancel"),
        };
        if change == "calendar" {
            assert_eq!(revision(), before, "a new source need not edit the event");
        }
        let newer = one(&h, &id);
        let selector = match action {
            "finish" => &control(&typed, key).finish_selector_id,
            "autosave" => &control(&typed, key).autosave_selector_id,
            other => other,
        };
        let failed = last(send(&h, &typed, tap(selector)));
        assert!(
            status_of(&failed).is_some_and(|status| status.refused),
            "{change}"
        );
        assert!(hero(&failed).title_edit.is_none() && hero(&failed).body_edit.is_none());
        assert!(facts(&failed).iter().all(|f| f.edit.is_none()));
        assert!(rendered(&failed).contains("Keep my draft"));
        assert!(rendered(&failed).contains("Not saved"));
        // A second tap sent before the rejection redraw cannot start another change.
        let still = last(send(&h, &failed, tap("key/edit")));
        assert_eq!(key_of(&still), key_of(&shown));
        assert_eq!(one(&h, &id), newer);
        assert!(rendered(&still).contains("Keep my draft"));
        let asked = last(send(&h, &still, tap("back")));
        assert!(rendered(&asked).contains("Discard changes?"));
        let kept = last(send(&h, &asked, tap("confirm/no")));
        assert!(rendered(&kept).contains("Keep my draft"));
        let asked = last(send(&h, &kept, tap("back")));
        let left = last(send(&h, &asked, tap("confirm/yes")));
        assert_eq!(key_of(&left), "calendar");
        assert_eq!(one(&h, &id), newer);
    }
}
