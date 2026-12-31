use super::promise_support::{call, command, phone, read, stage_bytes};
use centraid_api_proto::core_v1::{self as wire, member_widget_request::Operation};
use centraid_core::Handle;
use centraid_domain::apps::health::water;
use centraid_domain::read::Args;
use serde_json::{Value, json};

fn request(h: &Handle, op: Operation) -> wire::MemberWidgetResult {
    call(
        h,
        wire::room_request::Kind::MemberWidgets(wire::MemberWidgetRequest {
            owner_vault_id: h.device_vault_id(),
            time_zone: "UTC".into(),
            platform: "ios".into(),
            operation: Some(op),
        }),
    )
    .member_widgets
    .expect("member widgets")
}

pub fn place(h: &Handle, ids: &[&str]) -> Vec<wire::MemberWidgetCard> {
    request(
        h,
        Operation::Replace(wire::MemberWidgetPlacements {
            ids: ids.iter().copied().map(String::from).collect(),
            ahead: false,
        }),
    )
    .snapshot
    .unwrap()
    .cards
}

pub fn kept(h: &Handle) -> Vec<wire::MemberWidgetCard> {
    use base64::Engine as _;
    use prost::Message as _;
    let raw = h.device().unwrap().get("widget.member").unwrap().unwrap();
    let payload = serde_json::from_str::<Value>(&raw).unwrap();
    let data = base64::engine::general_purpose::STANDARD
        .decode(payload["snapshot"].as_str().unwrap())
        .unwrap();
    wire::MemberWidgetSnapshot::decode(data.as_slice())
        .unwrap()
        .cards
}

fn tap(h: &Handle, id: &str, token: &str) -> wire::MemberWidgetResult {
    request(
        h,
        Operation::Tap(wire::MemberWidgetTap {
            id: id.into(),
            token: token.into(),
        }),
    )
}

fn create(h: &Handle, title: &str, part: Value) -> String {
    command(
        h,
        "vault.add_item",
        json!({"title":title,"recipe":{"layout":"single","size":"small","look":"own","parts":[part]}}),
        title,
    )["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn totals(h: &Handle) -> centraid_vault::testdoor::WidgetTotals {
    h.with_vault(|v| Ok(centraid_vault::testdoor::widget_totals(v)?))
        .unwrap()
}

#[test]
fn glass_is_once_even_when_delivered_again_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "widget-glass");
    let id = create(&h, "Water", json!({"source":"water","button":true}));
    let _other = create(&h, "Never placed", json!({"source":"events"}));
    let cards = place(&h, &[&id, &id]);
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].answer, "0 L");
    assert_eq!(cards[0].drawing(), wire::MemberWidgetDrawing::Level);
    let button = cards[0].button.as_ref().unwrap();
    let result = tap(&h, &id, &button.token);
    assert!(result.committed, "{result:?}");
    assert!(result.snapshot.unwrap().cards[0].spoken.contains("0.25"));
    assert!(!tap(&h, &id, &button.token).committed);
    assert_eq!(totals(&h).water_entries, 1);
    drop(h);
    let h = super::promise_support::bare_phone(dir.path(), "widget-reopen");
    assert!(!tap(&h, &id, &button.token).committed);
    assert_eq!(totals(&h).water_entries, 1);
    assert!(place(&h, &[]).is_empty());
    assert!(h.device().unwrap().get("widget.member").unwrap().is_none());
    assert!(
        tap(&h, &id, &button.token)
            .snapshot
            .unwrap()
            .cards
            .is_empty()
    );
}

#[test]
fn tick_replaces_the_row_and_quick_add_opens_the_right_list() {
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "widget-row");
    let list = command(
        &h,
        "container.create",
        json!({"kind":"task_list","title":"Errands"}),
        "list",
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    for text in ["Buy apples", "Get tea", "Pick up bread"] {
        command(&h, "task.add", json!({"title":text,"parent_id":list}), text);
    }
    let part = json!({"source":"list","item_id":list,"button":true,"order":"name"});
    let small = create(&h, "Small", part.clone());
    assert!(place(&h, &[&small])[0].button.is_none());
    let id = command(
        &h,
        "vault.add_item",
        json!({"title":"Errands","recipe":{"layout":"single","size":"medium","look":"blue","parts":[part]}}),
        "medium",
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let cards = place(&h, &[&id]);
    assert_eq!(cards[0].ground, "blue");
    command(
        &h,
        "note.create",
        json!({"title":"Unrelated","body":"Away"}),
        "note",
    );
    assert!(cards[0].button.as_ref().unwrap().opens_app);
    assert!(!cards[0].rows[0].button.as_ref().unwrap().opens_app);
    let quick = tap(&h, &id, &cards[0].button.as_ref().unwrap().token);
    assert_eq!(quick.open_room, format!("reminders/list/{list}/new"));
    assert!(!quick.committed);
    let button = &cards[0].rows[0].button.as_ref().unwrap().token;
    let result = tap(&h, &id, button);
    assert!(result.committed, "{result:?}");
    let snapshot = result.snapshot.unwrap();
    assert!(!snapshot.cards[0].spoken.contains("Buy apples"));
    assert!(snapshot.cards[0].spoken.contains("Pick up bread"));
    assert!(!tap(&h, &id, button).committed);
    assert_eq!(totals(&h).open_reminders, 2);
    command(&h, "entity.trash", json!({"id":list}), "trash");
    let gone = request(&h, Operation::Refresh(true)).snapshot.unwrap();
    assert!(!gone.cards[0].spoken.contains("Get tea"));
    assert_eq!(
        tap(&h, &id, &gone.cards[0].open_token).open_room,
        format!("settings/widgets/edit/{id}")
    );
    command(&h, "entity.trash", json!({"id":id}), "gone");
    assert!(
        request(&h, Operation::Refresh(true))
            .snapshot
            .unwrap()
            .cards
            .is_empty()
    );
}

#[test]
fn taken_marks_one_named_dose_and_a_forged_or_stale_token_cannot_act() {
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "widget-medicine");
    for name in ["First", "Second"] {
        let med = h.with_vault(|v| Ok(v.ids().next())).unwrap();
        command(
            &h,
            "medicine.add",
            json!({"id":med,"title":name,"plan":{"dose":"one","starts_on":"2025-01-01","times":["00:00"],"rule":"FREQ=DAILY"}}),
            name,
        );
    }
    let id = create(&h, "Medicines", json!({"source":"medicines","button":true}));
    let cards = place(&h, &[&id]);
    let token = &cards[0].button.as_ref().unwrap().token;
    let stale = tap(&h, &id, "anything");
    assert!(!stale.committed);
    assert!(stale.snapshot.unwrap().cards[0].spoken.contains("First"));
    let result = tap(&h, &id, token);
    assert!(result.committed, "{result:?}");
    assert!(result.snapshot.unwrap().cards[0].spoken.contains("Second"));
    assert!(!tap(&h, &id, token).committed);
    assert_eq!(totals(&h).recorded_doses, 1);
}

#[test]
fn the_ready_widgets_act_once_and_open_the_right_rooms_with_nothing_chosen() {
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "widget-ready");
    let ids = [
        "health/small",
        "reminders/medium",
        "reminders/small",
        "today/large",
        "today/small",
    ];
    let by = |cards: &[wire::MemberWidgetCard], id: &str| {
        cards.iter().find(|card| card.id == id).unwrap().clone()
    };
    let empty = place(&h, &ids);
    assert_eq!(empty.len(), ids.len());
    let health = by(&empty, "health/small");
    assert_eq!(health.answer, "Open Centraid");
    for (id, room) in [
        ("health/small", "health"),
        ("reminders/small", "reminders"),
        ("today/small", "calendar"),
    ] {
        let opened = tap(&h, id, &by(&empty, id).open_token);
        assert_eq!(opened.open_room, room, "{id}");
        assert!(!opened.committed);
    }

    command(
        &h,
        "task.add",
        json!({"title":"Buy apples","due":"2025-01-01"}),
        "task",
    );
    let med = h.with_vault(|v| Ok(v.ids().next())).unwrap();
    command(
        &h,
        "medicine.add",
        json!({"id":med,"title":"Vitamin D","plan":{"dose":"one","starts_on":"2025-01-01","times":["00:00"],"rule":"FREQ=DAILY"}}),
        "medicine",
    );
    let cards = place(&h, &ids);
    let health = by(&cards, "health/small");
    let dose = &health.button.as_ref().unwrap().token;
    assert!(health.spoken.contains("Vitamin D"), "{health:?}");
    let list = by(&cards, "reminders/medium");
    let tick = &list.rows[0].button.as_ref().unwrap().token;
    let quick = tap(&h, &list.id, &list.button.as_ref().unwrap().token);
    assert_eq!(quick.open_room, "reminders/inbox/new");
    assert!(tap(&h, &health.id, dose).committed);
    assert!(!tap(&h, &health.id, dose).committed);
    let ticked = tap(&h, &list.id, tick);
    assert!(ticked.committed);
    assert!(!tap(&h, &list.id, tick).committed);
    assert_eq!(totals(&h).recorded_doses, 1);
    assert_eq!(totals(&h).open_reminders, 0);
    let small = by(&ticked.snapshot.unwrap().cards, "reminders/small");
    assert_eq!(small.answer, "Nothing due");
}

#[test]
fn failed_write_returns_the_original_row_and_the_button_can_retry() {
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "widget-refused");
    let id = create(&h, "Water", json!({"source":"water","button":true}));
    let fail = |block| {
        h.with_vault(|v| Ok(centraid_vault::testdoor::interrupt_water_log(v, block)?))
            .unwrap()
    };
    fail(true);
    let cards = place(&h, &[&id]);
    let token = &cards[0].button.as_ref().unwrap().token;
    let answer = tap(&h, &id, token);
    assert!(!answer.committed);
    assert!(!answer.message.is_empty());
    assert_eq!(answer.snapshot.unwrap().cards[0].spoken, cards[0].spoken);
    assert_eq!(totals(&h).water_entries, 0);
    fail(false);
    let fresh = place(&h, &[&id]);
    assert!(tap(&h, &id, &fresh[0].button.as_ref().unwrap().token).committed);
}

#[test]
fn trash_refreshes_the_device_copy_and_wrong_vault_cannot_request_it() {
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "widget-trash");
    let note = command(
        &h,
        "note.create",
        json!({"title":"Sensitive","body":"Offline payload"}),
        "note",
    );
    let id = create(
        &h,
        "Sensitive",
        json!({"source":"note","item_id":note["id"]}),
    );
    let cards = place(&h, &[&id]);
    assert!(cards[0].spoken.contains("Offline payload"));
    let query = wire::Request {
        kind: Some(wire::request::Kind::Room(wire::RoomRequest {
            kind: Some(wire::room_request::Kind::MemberWidgets(
                wire::MemberWidgetRequest {
                    owner_vault_id: "someone else".into(),
                    time_zone: "UTC".into(),
                    platform: "ios".into(),
                    operation: Some(Operation::Refresh(true)),
                },
            )),
        })),
    };
    assert!(h.call(&query).is_err());
    command(&h, "entity.trash", json!({"id":note["id"]}), "trash");
    while h.next_event(std::time::Duration::ZERO).unwrap().is_some() {}
    let cards = kept(&h);
    assert_eq!(cards[0].answer, "Deleted. Choose another");
    assert!(!cards[0].spoken.contains("Sensitive"));
}

use super::promise_support::{last, open, push, rendered, send, tap as press, text_change};
fn option(id: &str, value: &str) -> wire::room_event::Kind {
    wire::room_event::Kind::Change(wire::RoomChange {
        selector_id: id.to_string(),
        seq: 1,
        value: Some(wire::room_change::Value::Option(value.to_string())),
    })
}

fn active(h: &Handle) -> Vec<centraid_domain::apps::widgets::Saved> {
    centraid_domain::read::Reader::open(h.path())
        .unwrap()
        .all(
            &centraid_domain::apps::widgets::SAVED,
            &centraid_domain::read::Args::new(),
        )
        .unwrap()
        .into_iter()
        .filter(|s| !s.deleted)
        .collect()
}

fn select_platform(h: &Handle, platform: &str, pin: bool) -> wire::RoomShown {
    last(call(
        h,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "settings".into(),
            root: true,
            tab: "home".into(),
            platform: platform.into(),
            can_pin_widget: pin,
            wallpaper_colors: pin,
            time_zone: "UTC".into(),
            ..Default::default()
        }),
    ))
}

fn cards(shown: &wire::RoomShown) -> Vec<(String, wire::MemberWidgetCard)> {
    fn walk(blocks: &[wire::RoomBlock], out: &mut Vec<(String, wire::MemberWidgetCard)>) {
        use wire::room_block::Kind;
        for block in blocks {
            match &block.kind {
                Some(Kind::WidgetPreview(card)) => out.push((String::new(), card.clone())),
                Some(Kind::WidgetGallery(gallery)) => out.extend(
                    gallery
                        .tiles
                        .iter()
                        .map(|tile| (tile.selector_id.clone(), tile.card.clone().expect("a card"))),
                ),
                Some(Kind::Section(section)) => walk(&section.blocks, out),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    if let Some(wire::room::State::Ready(body)) = &shown.room.as_ref().unwrap().state {
        walk(&body.blocks, &mut out);
    }
    out
}

fn flag(id: &str, on: bool) -> wire::room_event::Kind {
    wire::room_event::Kind::Change(wire::RoomChange {
        selector_id: id.to_string(),
        seq: 1,
        value: Some(wire::room_change::Value::Flag(on)),
    })
}

#[test]
fn my_day_reorders_and_turns_parts_off_and_every_change_has_one_undo() {
    use centraid_vault::commands::widget::{Layout, Source};
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "widget-settings");
    let settings = select_platform(&h, "ios", true);
    let page = last(send(&h, &settings, press("row/widgets")));
    assert!(cards(&page).is_empty(), "{}", rendered(&page));
    let make = last(send(&h, &page, press("make")));
    let draft = last(send(&h, &make, press("several/my_day")));
    assert_eq!(cards(&draft).len(), 1);
    let toggled = last(send(&h, &draft, press("part/5")));
    assert!(
        rendered(&toggled).contains("Water today"),
        "{}",
        rendered(&toggled)
    );
    let reordered = last(send(&h, &toggled, press("up/5")));
    let placement = last(send(&h, &reordered, press("save")));
    let view = rendered(&placement);
    assert!(view.contains("Tap Edit, then Add Widget"), "{view}");
    let saved = active(&h);
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].recipe.layout, Layout::MyDay);
    assert_eq!(saved[0].recipe.parts[4].source, Source::Water);
    let id = &saved[0].id;
    let yours = open(&h, "settings/widgets");
    let shown = cards(&yours);
    assert_eq!(shown[0].0, format!("widget/{id}"));
    assert!(!shown.iter().any(|(id, _)| id == "ready/start/my_day"));
    let editor = last(send(&h, &yours, press(&format!("widget/{id}"))));
    let typed = last(send(&h, &editor, text_change("field/title", 1, "At dawn")));
    let changed = last(send(&h, &typed, press("save")));
    assert_eq!(active(&h)[0].title, "At dawn");
    let restored = last(send(&h, &changed, press("status/undo")));
    assert_eq!(active(&h)[0].title, "My day", "{}", rendered(&restored));
    let editor = last(send(&h, &restored, press(&format!("widget/{id}"))));
    let removed = last(send(&h, &editor, press("widget/menu/trash")));
    assert!(active(&h).is_empty(), "{}", rendered(&removed));
    let back = last(send(&h, &removed, press("status/undo")));
    assert_eq!(active(&h).len(), 1, "{}", rendered(&back));
    command(&h, "entity.trash", json!({"id":id}), "again");
    let trash = open(&h, "settings/widgets");
    let recovered = last(send(&h, &trash, press(&format!("restore/{id}"))));
    assert_eq!(active(&h).len(), 1);
    send(&h, &recovered, press("status/undo"));
    assert!(active(&h).is_empty());
}

#[test]
fn saving_on_android_asks_the_launcher_and_shows_the_steps_where_it_cannot() {
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "widget-pin");
    select_platform(&h, "android", true);
    let new = push(&h, "settings/widgets/start/week");
    let response = send(&h, &new, press("save"));
    let id = active(&h)[0].id.clone();
    assert!(response.effects.iter().any(|e| matches!(
        &e.kind,
        Some(wire::shell_effect::Kind::PinWidget(p))
            if p.id == id
                && p.owner_vault_id == h.device_vault_id()
                && p.card.as_ref().is_some_and(|card| card.label == "This week" && card.size == 2)
    )));
    send(&h, &last(response), press("status/undo"));
    assert!(active(&h).is_empty());
    select_platform(&h, "android", false);
    let draft = push(&h, "settings/widgets/start/water");
    let placement = last(send(&h, &draft, press("save")));
    assert!(
        rendered(&placement).contains("Tap Widgets"),
        "{}",
        rendered(&placement)
    );
    send(&h, &placement, press("status/undo"));
    assert!(active(&h).is_empty());
}

#[test]
fn custom_starts_empty_picks_a_list_and_saves_a_live_recipe() {
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "widget-pick");
    let list = command(
        &h,
        "container.create",
        json!({"kind":"task_list","title":"Errands"}),
        "list",
    );
    let id = list["id"].as_str().unwrap();
    command(
        &h,
        "task.add",
        json!({"title":"Oat milk","parent_id":id}),
        "task",
    );
    let new = open(&h, "settings/widgets/start/mix");
    assert!(rendered(&new).contains("Choose at least one part"));
    let picker = last(send(&h, &new, press("part/add")));
    let lists = last(send(&h, &picker, press("part/list")));
    let chosen = last(send(&h, &lists, press(&format!("choose/{id}"))));
    let card = &cards(&chosen)[0].1;
    assert_eq!(card.rows[0].text, "Errands", "{}", rendered(&chosen));
    assert_eq!(card.rows[0].detail, "1 to do");
    let named = last(send(
        &h,
        &chosen,
        text_change("field/title", 1, "Groceries"),
    ));
    send(&h, &named, press("save"));
    assert_eq!(active(&h)[0].recipe.parts[0].item_id.as_deref(), Some(id));
}

#[test]
fn a_countdown_offers_only_its_own_choices_and_ticks_the_list_that_is_picked() {
    use centraid_vault::commands::widget::Look;
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "widget-countdown");
    let event = command(
        &h,
        "event.propose",
        json!({"title":"Goa","timing":"all-day","starts":"2099-07-03"}),
        "event",
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let list = command(
        &h,
        "container.create",
        json!({"kind":"task_list","title":"Packing"}),
        "list",
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    command(
        &h,
        "task.add",
        json!({"title":"Passports","parent_id":list}),
        "task",
    );
    let make = open(&h, "settings/widgets/make");
    let events = last(send(&h, &make, press("one/event")));
    let draft = last(send(&h, &events, press(&format!("choose/{event}"))));
    let view = rendered(&draft);
    for word in ["A dot for each day", "The date", "What is left to do"] {
        assert!(view.contains(word), "{view}");
    }
    assert!(
        !view.contains("Show amounts") && !view.contains("Large"),
        "{view}"
    );
    let card = &cards(&draft)[0].1;
    assert_eq!(
        (card.ground.as_str(), card.dots.unwrap().lit),
        ("terracotta", 36)
    );
    let purple = last(send(&h, &draft, option("look", "purple")));
    assert_eq!(cards(&purple)[0].1.ground, "purple");
    let bare = last(send(&h, &purple, flag("field/dots", false)));
    assert!(cards(&bare)[0].1.dots.is_none());
    let picker = last(send(&h, &bare, flag("field/todo", true)));
    let picked = last(send(&h, &picker, press(&format!("choose/{list}"))));
    let card = &cards(&picked)[0].1;
    assert_eq!(card.heading, "1 left to do");
    assert_eq!(card.rows[0].text, "Passports");
    let small = last(send(&h, &picked, option("size", "small")));
    assert!(!rendered(&small).contains("What is left to do"));
    send(&h, &small, press("save"));
    let saved = &active(&h)[0];
    assert_eq!(saved.title, "Goa");
    assert_eq!(saved.recipe.look, Look::Purple);
}

#[test]
fn the_page_shows_what_the_vault_can_fill_and_leaves_out_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "widget-ready");
    command(
        &h,
        "note.create",
        json!({"title":"","body":"Taxi at 05:30"}),
        "note",
    );
    let page = open(&h, "settings/widgets");
    let ready = cards(&page);
    assert_eq!(ready.len(), 1, "{}", rendered(&page));
    assert_eq!(ready[0].1.answer, "Taxi at 05:30");
    let draft = last(send(&h, &page, press(&ready[0].0)));
    let foot = draft.room.as_ref().unwrap().foot.as_ref().unwrap();
    assert_eq!(foot.label, "Save and place");
    send(&h, &draft, press("save"));
    let again = cards(&open(&h, "settings/widgets"));
    assert_eq!(again.len(), 1);
    assert!(again[0].0.starts_with("widget/"));
}

#[test]
fn show_more_brings_a_whole_page_of_saved_widgets() {
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "widget-pages");
    for n in 0..30 {
        create(&h, &format!("Glass {n}"), json!({"source":"water"}));
    }
    let mut page = open(&h, "settings/widgets");
    for (own, more) in [(12, true), (24, true), (30, false)] {
        let shown = cards(&page);
        let saved = shown.iter().filter(|(id, _)| id.starts_with("widget/"));
        assert_eq!(saved.count(), own);
        assert_eq!(rendered(&page).contains("yours/more"), more);
        if more {
            page = last(send(&h, &page, press("yours/more")));
        }
    }
}

#[test]
fn an_unmounted_ui_can_deliver_a_button_and_removal_retires_it() {
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "closed-widget");
    let id = create(&h, "Water", json!({"source":"water","button":true}));
    let cards = place(&h, &[&id]);
    let token = &cards[0].button.as_ref().unwrap().token;
    drop(h);
    let h = super::promise_support::bare_phone(dir.path(), "cold-widget");
    let first = tap(&h, &id, token);
    assert!(first.committed);
    let new = first.snapshot.unwrap().cards.remove(0);
    assert!(place(&h, &[]).is_empty());
    assert!(h.device().unwrap().get("widget.member").unwrap().is_none());
    assert!(!tap(&h, &id, &new.button.as_ref().unwrap().token).committed);
    assert_eq!(totals(&h).water_entries, 1);
}

#[test]
fn system_picker_lists_only_live_recipe_names_without_installing_or_rendering_any() {
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "configuration");
    let water = create(&h, "My glass", json!({"source":"water","button":true}));
    let gone = create(&h, "Removed", json!({"source":"events"}));
    command(&h, "entity.trash", json!({"id":gone}), "trash");
    let page = request(&h, Operation::ChoicesAfter(String::new()));
    assert!(page.snapshot.is_none());
    let choices = page.choices.unwrap();
    assert!(choices.next.is_empty());
    assert_eq!(choices.items.len(), 1);
    assert_eq!(choices.items[0].id, water);
    assert_eq!(choices.items[0].title, "My glass");
    assert_eq!(choices.items[0].size(), wire::MemberWidgetSize::Small);
    assert!(h.device().unwrap().get("widget.member").unwrap().is_none());
    assert!(
        request(&h, Operation::Refresh(true))
            .snapshot
            .unwrap()
            .cards
            .is_empty()
    );
}

#[test]
fn every_item_menu_opens_an_inert_preview_and_save_the_right_source() {
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "widget-menus");
    let make = |name: &str, input: Value, key: &str| {
        command(&h, name, input, key)["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let list = make(
        "container.create",
        json!({"kind":"task_list","title":"Errands"}),
        "list",
    );
    let filter = make(
        "task_filter.create",
        json!({"title":"Important","lists":[list],"due":"today","sort":"priority"}),
        "filter",
    );
    let note = make(
        "note.create",
        json!({"title":"Packing","body":"Boots"}),
        "note",
    );
    let person = make("person.add", json!({"title":"Fran"}), "person");
    let account = make(
        "account.add",
        json!({"title":"Savings","type":"checking","currency":"USD"}),
        "account",
    );
    let goal = make(
        "goal.add",
        json!({"id":h.with_vault(|v|Ok(v.ids().next())).unwrap(),"account_id":account,"title":"Travel","target_minor":10000,"currency":"USD","starting_minor":3500}),
        "goal",
    );
    let album = make(
        "container.create",
        json!({"kind":"album","title":"Trip"}),
        "album",
    );
    let event = make(
        "event.propose",
        json!({"title":"Goa","timing":"all-day","starts":"2099-07-03"}),
        "event",
    );
    let file = stage_bytes(&h, "application/pdf", b"%PDF-1.4\n");
    let document = make(
        "document.add",
        json!({"title":"Lease.pdf","blob":file.content_hash,"size":file.byte_size,"media_type":"application/pdf"}),
        "document",
    );
    let picture = stage_bytes(&h, "image/jpeg", b"a shore");
    let photo = make(
        "photo.add",
        json!({"title":"Shore","blob":picture.content_hash,"size":picture.byte_size,"media_type":"image/jpeg","form":"photo"}),
        "photo",
    );
    for (prefix, id) in [
        ("calendar/event", event),
        ("docs/doc", document),
        ("photos/photo", photo),
        ("reminders/list", list),
        ("reminders/filter", filter),
        ("notes/note", note),
        ("person", person),
        ("money/goal", goal),
        ("photos/album", album),
    ] {
        let page = open(&h, &format!("{prefix}/{id}"));
        let button = page
            .room
            .as_ref()
            .unwrap()
            .header
            .as_ref()
            .unwrap()
            .keys
            .iter()
            .filter_map(|key| key.menu.as_ref())
            .flat_map(|m| &m.sections)
            .flat_map(|sec| &sec.items)
            .find(|i| i.label == "Add as widget")
            .unwrap_or_else(|| panic!("{prefix} missing action: {}", rendered(&page)));
        let draft = last(send(&h, &page, press(&button.selector_id)));
        let card = &cards(&draft)[0].1;
        assert!(
            card.open_token.is_empty() && card.rows.iter().all(|row| row.open_token.is_empty())
        );
        assert!(
            card.button
                .as_ref()
                .is_none_or(|button| button.token.is_empty())
        );
        let page = last(send(&h, &draft, press("save")));
        assert!(
            active(&h)
                .iter()
                .any(|w| w.recipe.parts[0].item_id.as_ref() == Some(&id)),
            "{prefix}: {}",
            rendered(&page)
        );
    }
    assert_eq!(active(&h).len(), 9);
    assert!(h.device().unwrap().get("widget.member").unwrap().is_none());
}

#[test]
fn two_simultaneous_deliveries_of_a_glass_commit_once() {
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "same-glass");
    let id = create(&h, "Water", json!({"source":"water","button":true}));
    let cards = place(&h, &[&id]);
    let token = &cards[0].button.as_ref().unwrap().token;
    let start = std::sync::Barrier::new(2);
    let send = || {
        start.wait();
        tap(&h, &id, token).committed
    };
    std::thread::scope(|scope| {
        let other = scope.spawn(send);
        let first = send();
        assert_ne!(first, other.join().unwrap());
    });
    assert_eq!(totals(&h).water_entries, 1);
}

#[test]
fn the_picker_pages_past_trash_and_an_overfull_placement_keeps_the_last_set() {
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "widget-cap");
    for n in 0..83 {
        create(
            &h,
            &format!("Glass {n}"),
            json!({"source":"water","button":true}),
        );
    }
    let saved = active(&h);
    let (gone, kept) = saved.split_at(50);
    for widget in gone {
        command(
            &h,
            "entity.trash",
            json!({"id":widget.id}),
            &format!("trash/{}", widget.id),
        );
    }
    let choices = |after| request(&h, Operation::ChoicesAfter(after)).choices.unwrap();
    let mut page = choices(String::new());
    assert!(page.items.is_empty());
    let mut offered = Vec::new();
    while !page.next.is_empty() {
        page = choices(page.next);
        offered.extend(page.items.iter().map(|row| row.id.clone()));
    }
    let ids: Vec<_> = kept.iter().map(|saved| saved.id.as_str()).collect();
    assert_eq!(ids.len(), 33);
    assert_eq!(offered, ids);
    let mut slots = ids[..32].to_vec();
    slots.push(ids[0]);
    let ready = ["today/small", "today/large", "health/small", "next"];
    let beside = place(&h, &[slots.as_slice(), &ready].concat());
    assert_eq!(beside.len(), 32 + ready.len());
    let placed = place(&h, &slots);
    assert_eq!(placed.len(), 32);
    let too_many = wire::MemberWidgetRequest {
        owner_vault_id: h.device_vault_id(),
        time_zone: "UTC".into(),
        platform: "ios".into(),
        operation: Some(Operation::Replace(wire::MemberWidgetPlacements {
            ahead: false,
            ids: ids.iter().copied().map(String::from).collect(),
        })),
    };
    let query = wire::Request {
        kind: Some(wire::request::Kind::Room(wire::RoomRequest {
            kind: Some(wire::room_request::Kind::MemberWidgets(too_many)),
        })),
    };
    assert!(h.call(&query).is_err());
    let refreshed = request(&h, Operation::Refresh(true)).snapshot.unwrap();
    assert_eq!(refreshed.cards, placed);
    let button = placed[0].button.as_ref().unwrap();
    assert!(!tap(&h, ids[1], &button.token).committed);
    assert!(place(&h, &[]).is_empty());
    assert!(!tap(&h, ids[0], &button.token).committed);
    assert_eq!(totals(&h).water_entries, 0);
}

#[test]
fn only_water_changes_the_glass_button_and_a_glass_after_an_undo_is_new() {
    let dir = tempfile::tempdir().unwrap();
    let h = phone(dir.path(), "widget-steady");
    let id = create(&h, "Water", json!({"source":"water","button":true}));
    let drawn = place(&h, &[&id]);
    command(&h, "task.add", json!({"title":"Elsewhere"}), "elsewhere");
    assert_eq!(place(&h, &[&id]), drawn);
    let first = &drawn[0].button.as_ref().unwrap().token;
    let poured = tap(&h, &id, first);
    assert!(poured.committed);

    let entry = read(&h, &water::DAY, &Args::new().day("day", "2026-11-26"))
        .remove(0)
        .id;
    command(&h, "entity.trash", json!({"ids":[entry]}), "undo");
    let after = place(&h, &[&id]);
    assert_eq!(after[0].answer, "0 L");
    let again = &after[0].button.as_ref().unwrap().token;
    assert_ne!(again, first);
    let poured = tap(&h, &id, again);
    assert!(poured.committed);
    assert_eq!(poured.snapshot.unwrap().cards[0].answer, "0.25 L");
}

#[test]
fn a_glass_left_on_yesterdays_card_does_not_write_today() {
    use super::promise_support::{clock, phone_at};
    let dir = tempfile::tempdir().unwrap();
    let now = clock();
    let h = phone_at(dir.path(), "widget-midnight", now.clone());
    let id = create(&h, "Water", json!({"source":"water","button":true}));
    let cards = place(&h, &[&id]);
    let yesterday = &cards[0].button.as_ref().unwrap().token;
    now.advance_ms(86_400_000);
    let stale = tap(&h, &id, yesterday);
    assert!(!stale.committed);
    let cards = stale.snapshot.unwrap().cards;
    let today = &cards[0].button.as_ref().unwrap().token;
    assert!(tap(&h, &id, today).committed);
    assert!(!tap(&h, &id, today).committed);
    assert_eq!(totals(&h).water_entries, 1);
}
