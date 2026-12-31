//! Each kind of answer in a saved chat, and what each tap in it does. Today is Thursday 26 November
//! 2026.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_domain::read::Args;
use serde_json::{Value, json};

use crate::promise_support::stage_bytes;
use crate::room_support::{command, first, open, phone, reader, room_call, tap, text};

const TINY_PNG: &[u8] = include_bytes!("../../../../assets/assist/bundle-health/red.png");

fn made(handle: &Handle, name: &str, input: Value, key: &str) -> String {
    command(handle, name, input, key)["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

fn saved(handle: &Handle, reply: Value, cards: &[&str]) -> wire::RoomShown {
    let cards: Vec<_> = cards
        .iter()
        .map(|id| match id.strip_prefix("home:") {
            Some(id) => json!({ "entity_id": id, "qualifier": "home" }),
            None => json!({ "entity_id": id }),
        })
        .collect();
    let turn = command(
        handle,
        "thread.save_turn",
        json!({"turn": {"question": {"text": "A question"},
            "answer": {"outcome": "answered", "text": "As it was said", "reply": reply, "cards": cards}}}),
        "turn",
    );
    open(
        handle,
        &format!("chat/{}", turn["thread_id"].as_str().expect("a chat")),
        true,
    )
}

fn messages(shown: &wire::RoomShown) -> Vec<wire::RoomChatMessage> {
    let Some(wire::room::State::Ready(ready)) = &shown.room.as_ref().expect("a room").state else {
        panic!("not ready: {shown:?}");
    };
    ready
        .blocks
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::ChatThread(thread)) => Some(thread.messages.clone()),
            _ => None,
        })
        .expect("a conversation")
}

fn reply(shown: &wire::RoomShown) -> wire::RoomChatReply {
    messages(shown)
        .pop()
        .expect("an answer")
        .reply
        .expect("a reply")
}

fn lead(shown: &wire::RoomShown) -> String {
    reply(shown)
        .lead
        .expect("a sentence")
        .spans
        .into_iter()
        .map(|span| span.text)
        .collect()
}

fn labels(shown: &wire::RoomShown) -> Vec<String> {
    reply(shown)
        .buttons
        .into_iter()
        .map(|button| button.label)
        .collect()
}

/// Taps a control of the answer: the same message is drawn again and none is added.
fn change(handle: &Handle, shown: &wire::RoomShown, selector_id: &str) -> wire::RoomShown {
    assert!(!selector_id.is_empty());
    let next = first(tap(handle, shown.instance, selector_id));
    assert_eq!(messages(&next).len(), messages(shown).len());
    next
}

fn press(handle: &Handle, shown: &wire::RoomShown, label: &str) -> wire::RoomShown {
    let button = reply(shown)
        .buttons
        .into_iter()
        .find(|button| button.label == label)
        .unwrap_or_else(|| panic!("no {label}: {:?}", labels(shown)));
    change(handle, shown, &button.selector_id)
}

/// The page a tap opens. The chat is opened again behind it, so `shown` can still be tapped.
fn opened(handle: &Handle, shown: &mut wire::RoomShown, selector_id: &str) -> String {
    assert!(!selector_id.is_empty());
    let page = first(tap(handle, shown.instance, selector_id));
    *shown = open(handle, &shown.room.as_ref().expect("a chat").key, true);
    page.room.expect("a page").key
}

/// The page the button that puts the answer on the Home Screen opens.
fn widget(handle: &Handle, shown: &mut wire::RoomShown) -> String {
    let button = reply(shown)
        .buttons
        .into_iter()
        .find(|button| button.label == "Add to Home Screen")
        .expect("the widget button");
    opened(handle, shown, &button.selector_id)
}

fn figure(handle: &Handle, metric: &str, day: &str, value: f64) {
    command(
        handle,
        "measurement.add",
        json!({ "day": day, "metric": metric, "value": value }),
        &format!("{metric}-{day}"),
    );
}

#[test]
fn sleep_is_a_graph_that_steps_and_widens_in_place_and_opens_health_on_the_same_dates() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "chat-reply-sleep");
    for (day, minutes) in [
        ("2026-11-14", 400.0),
        ("2026-11-20", 420.0),
        ("2026-11-22", 420.0),
        ("2026-11-26", 480.0),
    ] {
        figure(&handle, "sleep_min", day, minutes);
    }
    let mut shown = saved(
        &handle,
        json!({"kind": "health", "metric": "sleep_min",
            "days": {"from": "2026-11-20", "to": "2026-11-26"}}),
        &[],
    );
    assert_eq!(
        lead(&shown),
        "You slept 8 h last night, 40 minutes above your average this week."
    );
    let graph = reply(&shown).graph.expect("bars");
    assert_eq!(graph.ground, "night");
    assert_eq!(
        (graph.figure.as_str(), graph.caption.as_str()),
        ("8 h", "last night")
    );
    assert_eq!(graph.bars.len(), 7);
    assert_eq!(graph.bars.iter().filter(|bar| bar.absent).count(), 4);
    assert!(graph.bars[6].bright && graph.bars[6].height_milli == 1000);
    assert!(
        graph
            .a11y_label
            .ends_with("Highest 8 h today, lowest 7 h on Friday 20 November."),
        "{}",
        graph.a11y_label
    );
    assert!(!graph.later.as_ref().unwrap().enabled);
    let source = reply(&shown).source.expect("the page");
    assert_eq!(source.text, "Sleep, 20 to 26 November");
    assert_eq!(
        opened(&handle, &mut shown, &source.selector_id),
        "health/metric/sleep_min/2026-11-20/2026-11-26"
    );
    assert_eq!(widget(&handle, &mut shown), "settings/widgets/start/sleep");

    let earlier = change(&handle, &shown, &graph.earlier.unwrap().selector_id);
    assert_eq!(
        lead(&earlier),
        "You slept 6 h 40 a night from 13 to 19 November."
    );
    let graph = reply(&earlier).graph.unwrap();
    assert!(graph.later.as_ref().unwrap().enabled);
    let month = graph.spans.iter().find(|s| s.label == "Month").unwrap();
    let month = change(&handle, &earlier, &month.selector_id);
    let graph = reply(&month).graph.unwrap();
    assert_eq!(graph.bars.len(), 30);
    assert!(graph.average_milli > 0);
}

#[test]
fn spending_is_a_graph_and_one_button_narrows_it_and_takes_that_back() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "chat-reply-spending");
    let account = made(
        &handle,
        "account.add",
        json!({"title": "Everyday", "type": "checking", "currency": "USD"}),
        "account",
    );
    let home = made(&handle, "category.add", json!({"title": "Home"}), "home");
    let food = made(
        &handle,
        "category.add",
        json!({"title": "Eating out"}),
        "food",
    );
    for (n, (day, minor, title, category)) in [
        ("2026-11-02", -9_000, "Rent", Some(&home)),
        ("2026-11-10", -3_000, "Noma Bar", Some(&food)),
        ("2026-11-20", -1_250, "Cafe Lume", Some(&food)),
        ("2026-11-21", 90_000, "Payroll", None),
    ]
    .into_iter()
    .enumerate()
    {
        let mut input = json!({"account_id": account, "posted_on": day, "amount": centraid_vault::commands::money::magnitude(minor, "USD"), "flow": centraid_vault::commands::money::flow(minor), "title": title});
        if let Some(category) = category {
            input["category_id"] = json!(category);
        }
        command(&handle, "transaction.add", input, &format!("txn-{n}"));
    }
    let shown = saved(
        &handle,
        json!({"kind": "spending", "days": {"from": "2026-11-01", "to": "2026-11-30"}}),
        &[],
    );
    assert_eq!(
        lead(&shown),
        "You spent $132.50 so far in November. The largest was Rent, $90."
    );
    let drawn = reply(&shown);
    assert_eq!(drawn.graph.as_ref().unwrap().ground, "navy");
    let source = drawn.source.unwrap();
    assert_eq!(source.text, "3 payments, 1 to 26 November");
    let page = text(&first(tap(&handle, shown.instance, &source.selector_id)));
    let mut shown = open(&handle, &shown.room.as_ref().unwrap().key, true);
    assert_eq!(
        widget(&handle, &mut shown),
        "settings/widgets/start/spending"
    );
    assert!(
        page.contains("Noma Bar") && !page.contains("Payroll"),
        "{page}"
    );

    assert!(
        reply(&shown)
            .buttons
            .iter()
            .all(|button| button.label != "Only home"),
        "one payment is no graph"
    );
    let only = press(&handle, &shown, "Only eating out");
    assert_eq!(
        lead(&only),
        "You spent $42.50 on eating out so far in November. The largest was Noma Bar, $30."
    );
    let on = reply(&only)
        .buttons
        .into_iter()
        .find(|button| button.primary)
        .expect("the dark button");
    assert_eq!(on.icon, "X");
    let back = change(&handle, &only, &on.selector_id);
    assert_eq!(lead(&back), lead(&shown));
}

#[test]
fn reminders_are_ticked_in_the_answer_and_one_list_takes_another() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "chat-reply-list");
    let list = made(
        &handle,
        "container.add",
        json!({"kind": "task_list", "title": "Errands"}),
        "list",
    );
    let tasks = ["Buy milk", "Post the letter"].map(|title| {
        made(
            &handle,
            "task.add",
            json!({"title": title, "parent_id": list}),
            title,
        )
    });
    let shown = saved(
        &handle,
        json!({"kind": "items", "of": "task", "total": 2}),
        &[&format!("home:{list}"), &tasks[0], &tasks[1]],
    );
    assert_eq!(lead(&shown), "Two things on Errands.");
    let milk = |shown: &wire::RoomShown| {
        let mut rows = reply(shown).rows.into_iter();
        rows.find(|row| row.title == "Buy milk").expect("its row")
    };
    let row = milk(&shown);
    let Some(wire::room_mark::Kind::Check(check)) = row.mark.and_then(|mark| mark.kind) else {
        panic!("a reminder has its tick");
    };
    let mut ticked = change(&handle, &shown, &check.selector_id);
    let row = milk(&ticked);
    assert!(
        matches!(row.mark.and_then(|mark| mark.kind),
            Some(wire::room_mark::Kind::Check(check)) if check.state() == wire::RoomCheckState::On),
        "a done reminder stays in the answer"
    );
    let add = reply(&ticked).add.expect("the list takes another");
    assert_eq!(add.label, "Add something");
    let form = opened(&handle, &mut ticked, &add.selector_id);
    assert!(form.contains(&list), "{form}");
}

#[test]
fn what_was_due_is_not_named_once_it_is_moved_past_the_days_asked() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "chat-reply-moved");
    let tasks = ["Buy milk", "Post the letter"].map(|title| {
        made(
            &handle,
            "task.add",
            json!({"title": title, "due": "2026-11-26"}),
            title,
        )
    });
    let shown = saved(
        &handle,
        json!({"kind": "items", "of": "task", "total": 2, "state": "due",
            "days": {"from": "2026-11-26", "to": "2026-11-26"}}),
        &[&tasks[0], &tasks[1]],
    );
    assert_eq!(
        lead(&shown),
        "Two reminders are due by today. Buy milk is for today."
    );
    let late = made(
        &handle,
        "task.add",
        json!({"title": "Catch up with Dana", "due": "2026-11-20"}),
        "late",
    );
    let overdue = saved(
        &handle,
        json!({"kind": "items", "of": "task", "total": 3, "state": "due",
            "days": {"from": "2026-11-26", "to": "2026-11-26"}}),
        &[&tasks[0], &late, &tasks[1]],
    );
    assert_eq!(
        lead(&overdue),
        "Three reminders are due by today. The oldest is Catch up with Dana, from Friday 20 November."
    );
    for id in &tasks {
        command(
            &handle,
            "task.edit",
            json!({"id": id, "due": "2026-11-27"}),
            &format!("move-{id}"),
        );
    }
    let key = shown.room.expect("a chat").key;
    assert_eq!(
        lead(&open(&handle, &key, true)),
        "Two reminders are due by today."
    );
}

#[test]
fn photos_are_a_grid_whose_last_tile_opens_the_rest() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = crate::promise_support::phone(dir.path(), "chat-reply-photos");
    let photos: Vec<_> = (0..9)
        .map(|n| {
            let staged = stage_bytes(
                &handle,
                "image/png",
                &[TINY_PNG, format!("{n}").as_bytes()].concat(),
            );
            made(
                &handle,
                "photo.add",
                json!({"blob": staged.content_hash, "size": staged.byte_size,
                    "media_type": "image/png", "title": format!("Beach {n}"),
                    "taken_at": format!("2025-11-{:02}T09:00:00.000Z", 14 + n / 2)}),
                &format!("photo-{n}"),
            )
        })
        .collect();
    let ids: Vec<&str> = photos.iter().map(String::as_str).collect();
    let mut shown = saved(
        &handle,
        json!({"kind": "items", "of": "photo", "total": 9}),
        &ids,
    );
    let grid = reply(&shown).photos.expect("a grid");
    assert!(grid.tiles.len() < 9);
    let more = grid.more.expect("the rest");
    assert_eq!(more.label, format!("{} more", 9 - grid.tiles.len()));
    assert!(opened(&handle, &mut shown, &more.selector_id).starts_with("photos"));
    assert!(opened(&handle, &mut shown, &grid.tiles[0].selector_id).contains(&photos[0]));
    assert_eq!(
        widget(&handle, &mut shown),
        format!("settings/widgets/new/{}", photos[0])
    );
}

#[test]
fn picking_one_of_two_people_answers_in_place_and_the_saved_chat_keeps_the_pick() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "chat-reply-which");
    let ravis: Vec<_> = [("Ravi Kumar", "2026-12-04"), ("Ravi Shah", "2027-02-01")]
        .iter()
        .map(|(name, birthday)| {
            let id = made(&handle, "person.add", json!({"title": name}), name);
            command(
                &handle,
                "person.add_date",
                json!({"id": id, "date": birthday.replace("2026", "1985").replace("2027", "1990"), "kind": "birthday"}),
                &format!("{name}-birthday"),
            );
            id
        })
        .collect();
    let shown = saved(
        &handle,
        json!({"kind": "which", "name": "Ravi"}),
        &[&ravis[0], &ravis[1]],
    );
    assert_eq!(lead(&shown), "Which Ravi?");
    let faces = reply(&shown).faces;
    assert_eq!(
        faces
            .iter()
            .map(|face| face.name.as_str())
            .collect::<Vec<_>>(),
        ["Ravi Kumar", "Ravi Shah"]
    );
    let picked = change(&handle, &shown, &faces[0].selector_id);
    assert_eq!(
        lead(&picked),
        "Ravi Kumar turns 41 on Friday 4 December, in 8 days."
    );
    assert!(reply(&picked).face.is_some() && reply(&picked).faces.is_empty());
    let key = picked.room.as_ref().unwrap().key.clone();
    let again = open(&handle, &key, true);
    assert_eq!(lead(&again), lead(&picked));

    let reminded = press(&handle, &again, "Remind me the day before");
    assert!(!labels(&reminded).contains(&"Remind me the day before".to_owned()));
    let other = press(&handle, &reminded, "Ravi Shah instead");
    assert!(
        lead(&other).starts_with("Ravi Shah turns 37 on"),
        "{}",
        lead(&other)
    );
    assert_eq!(lead(&open(&handle, &key, true)), lead(&other));
}

#[test]
fn more_than_four_people_of_one_name_are_rows() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "chat-reply-which-rows");
    let names = ["Kumar", "Shah", "Rao", "Iyer", "Nair"].map(|last| format!("Ravi {last}"));
    let ids = names
        .each_ref()
        .map(|name| made(&handle, "person.add", json!({"title": name}), name));
    let held: Vec<&str> = ids.iter().map(String::as_str).collect();
    let shown = |held: &[&str]| saved(&handle, json!({"kind": "which", "name": "Ravi"}), held);
    assert_eq!(reply(&shown(&held[..4])).faces.len(), 4);
    let many = shown(&held);
    assert!(reply(&many).faces.is_empty());
    let rows = reply(&many).rows;
    assert_eq!(rows.len(), 5);
    let picked = change(&handle, &many, &rows[1].selector_id);
    assert!(lead(&picked).starts_with(&names[1]), "{}", lead(&picked));
    assert!(reply(&picked).face.is_some() && reply(&picked).buttons.len() <= 3);
}

#[test]
fn a_shape_no_command_answers_says_so_and_offers_what_does() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "chat-reply-cannot");
    figure(&handle, "steps", "2026-10-05", 9000.0);
    figure(&handle, "steps", "2026-09-05", 7000.0);
    let shown = saved(
        &handle,
        json!({"kind": "cannot", "what": "compare_months", "metric": "steps"}),
        &[],
    );
    assert_eq!(
        lead(&shown),
        "I can’t compare months yet. I can show you each one."
    );
    assert_eq!(labels(&shown), ["October", "September"]);
    let october = press(&handle, &shown, "October");
    assert!(reply(&october).graph.is_some(), "{}", text(&october));
    assert!(lead(&october).contains("October"), "{}", lead(&october));
}

#[test]
fn an_answer_about_one_item_forgets_its_name_with_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "chat-reply-gone");
    let event = made(
        &handle,
        "event.add",
        json!({"title": "Lunch with Ana", "starts": "2026-11-26T11:15", "ends": "2026-11-26T12:30",
            "timing": "floating", "location": "Café Lume"}),
        "event",
    );
    let mut shown = saved(
        &handle,
        json!({"kind": "items", "of": "event", "total": 1}),
        &[&event],
    );
    assert_eq!(
        lead(&shown),
        "Lunch with Ana is today, 11:15 to 12:30 at Café Lume."
    );
    shown = first(room_call(
        &handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: shown.room.as_ref().unwrap().key.clone(),
            platform: "ios".to_owned(),
            tab: "home".to_owned(),
            root: true,
            ..Default::default()
        }),
    ));
    assert_eq!(labels(&shown), ["Directions"]);
    let name = reply(&shown)
        .lead
        .unwrap()
        .spans
        .into_iter()
        .find(|span| !span.selector_id.is_empty())
        .expect("the name is a link");
    assert_eq!(name.text, "Lunch with Ana");
    assert!(opened(&handle, &mut shown, &name.selector_id).contains(&event));
    let key = shown.room.as_ref().unwrap().key.clone();
    command(&handle, "entity.trash", json!({"ids": [event]}), "trash");
    let gone = open(&handle, &key, true);
    assert_eq!(lead(&gone), "An item you deleted");
    assert!(!text(&gone).contains("Lunch with Ana"));
}

#[test]
fn the_note_stands_under_the_last_of_two_open_answers_and_saves_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "chat-reply-talk");
    let turn = |thread: Option<&str>, asked: &str, said: &str| {
        let mut input = json!({"turn": {"question": {"text": asked},
            "answer": {"outcome": "answered", "text": said, "reply": {"kind": "talk"}}}});
        if let Some(thread) = thread {
            input["thread_id"] = json!(thread);
        }
        command(&handle, "thread.save_turn", input, asked)["thread_id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let thread = turn(None, "What goes with rice?", "Lemons and herbs.");
    turn(Some(&thread), "And to drink?", "Iced tea.");
    let shown = open(&handle, &format!("chat/{thread}"), true);
    let drawn = messages(&shown);
    assert!(drawn[1].reply.is_none());
    assert_eq!(
        reply(&shown).note,
        "A general answer, not from your things. It can be wrong."
    );
    let _ = press(&handle, &shown, "Save as a note");
    let note = reader(&handle)
        .run(&centraid_domain::apps::notes::LIST, &Args::new())
        .expect("the notes")
        .rows
        .into_iter()
        .find(|note| note.title == "And to drink?");
    assert!(note.is_some());
}
