use super::common::World;
use centraid_domain::apps::widgets::{
    self, Clock, DoseState, Drawing, Saved, Target, Tone, Widget,
};
use centraid_domain::read::Args;
use centraid_vault::commands::widget::{
    Countdown, Layout, Look, Order, Part, Recipe, Size, Source,
};
use centraid_vault::time::{FireZone, recurrence::parse_instant_ms};
use serde_json::json;

fn at(zone: &FireZone, now: &str) -> Clock<'static> {
    let zone = Box::leak(Box::new(FireZone::named(zone.name()).unwrap()));
    Clock {
        now: parse_instant_ms(now).unwrap(),
        zone,
        twelve: false,
        hidden: &[],
    }
}

fn utc(time: &str) -> Clock<'static> {
    at(
        &FireZone::named("UTC").unwrap(),
        &format!("2026-06-15T{time}:00Z"),
    )
}

fn one(source: Source, id: Option<&str>) -> Saved {
    Saved::preview(
        "Mine".into(),
        Recipe::single(Part::new(source, id.map(str::to_owned))),
    )
}

fn sized(source: Source, id: Option<&str>, size: Size) -> Saved {
    let mut saved = one(source, id);
    saved.recipe.size = size;
    saved
}

fn drawn(w: &World, clock: &Clock<'_>, saved: &Saved) -> Widget {
    widgets::render(&w.reader(), clock, std::slice::from_ref(saved))
        .unwrap()
        .remove(0)
}

fn label(view: &Widget) -> String {
    format!("{}{}", view.label, view.label_tail)
}

fn words(view: &Widget) -> String {
    let label = label(view);
    let rows = view
        .rows
        .iter()
        .flat_map(|row| [row.text.as_str(), &row.detail, &row.spoken]);
    [
        label.as_str(),
        &view.answer,
        &view.note,
        &view.more,
        &view.spoken,
    ]
    .into_iter()
    .chain(rows)
    .collect::<Vec<_>>()
    .join("|")
}

fn new_id(w: &World) -> String {
    w.vault.ids().next()
}

#[test]
fn my_day_changes_with_the_day_and_never_shows_a_figure_that_is_off() {
    let w = World::new("my-day");
    w.ok("event.add", json!({"title":"Lunch with Ana","timing":"floating","starts":"2026-06-15T11:15","ends":"2026-06-15T12:30","location":"Café Mondegar","travel_min":20}));
    w.ok("event.add", json!({"title":"Standup","timing":"floating","starts":"2026-06-16T09:30","ends":"2026-06-16T10:00"}));
    w.ok("medicine.add", json!({"id":new_id(&w),"title":"Vitamin D","plan":{"starts_on":"2026-01-01","dose":"one","times":["08:00","21:00"],"rule":"FREQ=DAILY"}}));
    let account = w.made(
        "account.add",
        json!({"title":"Savings","type":"checking","currency":"USD"}),
    );
    w.ok("transaction.add_repeat", json!({"id":new_id(&w),"account_id":account,"term":{"mode":"ask","starts_on":"2026-06-15","rrule":"FREQ=MONTHLY","payment":{"title":"Rent","amount": "3141.59", "flow": "out"}}}));
    let bill = w.made(
        "task.add",
        json!({"title":"Pay the electricity bill","due":"2026-06-15"}),
    );
    let old = w.made("task.add", json!({"title":"Old one","due":"2026-06-10"}));
    let mut saved = Saved::preview("My day".into(), widgets::my_day());

    let morning = drawn(&w, &utc("08:10"), &saved);
    assert_eq!(morning.ground, "morning");
    assert_eq!(morning.answer, "Monday 15");
    assert_eq!(morning.note, "Lunch with Ana at 11:15");
    assert_eq!(morning.rows.len(), 3, "{morning:?}");
    assert!(morning.rows[0].main);
    assert_eq!(morning.rows[0].text, "Vitamin D");
    assert_eq!(morning.rows[0].detail, "Due at 08:00");
    assert!(matches!(
        morning.rows[0].button.as_ref().unwrap().target,
        Target::Taken(..)
    ));
    assert_eq!(morning.rows[2].text, "Old one");
    assert_eq!(morning.rows[2].detail, "First of 2 reminders");
    assert!(!words(&morning).contains("141"), "{}", words(&morning));
    assert!(morning.refresh.windows(2).all(|w| w[0] < w[1]));

    let next = drawn(&w, &utc("10:40"), &saved);
    assert_eq!(next.ground, "blue");
    assert_eq!(next.answer, "In ");
    assert_eq!(
        next.answer_until,
        parse_instant_ms("2026-06-15T11:15:00Z").unwrap()
    );
    assert_eq!(next.note, "Leave by 10:55");
    assert_eq!(next.rows[0].text, "Lunch with Ana");
    assert_eq!(next.rows[0].detail, "Café Mondegar, 11:15");
    assert!(next.ribbon.as_ref().unwrap().now.is_some());

    let evening = drawn(&w, &utc("20:40"), &saved);
    assert_eq!(evening.ground, "night");
    assert_eq!(evening.answer, "5 left today");
    assert_eq!(evening.note, "2 reminders, 2 doses, 1 payment");
    assert_eq!(evening.rows[0].text, "Tomorrow starts at 09:30");
    w.ok("task.complete", json!({"id":bill}));
    let ticked = drawn(&w, &utc("20:40"), &saved);
    assert!(ticked.answer.starts_with("4 left"), "{ticked:?}");
    w.ok("task.complete", json!({"id":old}));
    let done = drawn(&w, &utc("20:40"), &saved);
    assert_eq!(done.answer, "3 left today");
    assert_eq!(done.note, "2 doses, 1 payment");

    saved.recipe.show_amounts = true;
    saved.recipe.parts.retain(|p| p.source == Source::Payments);
    saved.recipe.layout = Layout::Mix;
    assert!(words(&drawn(&w, &utc("08:10"), &saved)).contains("3,141.59"));
    saved.recipe.look = Look::Purple;
    assert_eq!(drawn(&w, &utc("08:10"), &saved).ground, "purple");
}

#[test]
fn one_read_draws_many_widgets_and_the_near_facts_need_one_more() {
    let w = World::new("widget-batch");
    let list = w.made(
        "container.add",
        json!({"kind":"task_list","title":"Errands","color":"raspberry"}),
    );
    w.ok("task.add", json!({"title":"Bananas","parent_id":list}));
    let other = w.made(
        "container.add",
        json!({"kind":"task_list","title":"Garden"}),
    );
    let note = w.made("note.add", json!({"title":"","body":"Taxi at 05:30"}));
    let reader = w.reader();
    let clock = utc("10:00");
    let mut all = vec![
        one(Source::List, Some(&list)),
        one(Source::Water, None),
        one(Source::Note, Some(&note)),
        one(Source::Reminders, None),
        one(Source::Spending, None),
        Saved::preview("My day".into(), widgets::my_day()),
    ];
    let before = reader.answered();
    let views = widgets::render(&reader, &clock, &all).unwrap();
    assert_eq!(reader.answered() - before, 1);
    assert_eq!(views.len(), 6);
    assert_eq!(views[0].ground, "rose");
    assert_eq!(views[0].rows[0].text, "Bananas");
    assert_eq!(views[2].answer, "Taxi at 05:30");
    all.push(one(Source::List, Some(&other)));
    all.push(one(Source::Events, None));
    w.ok(
        "event.add",
        json!({"title":"Dentist","timing":"floating","starts":"2026-06-15T15:00"}),
    );
    let before = reader.answered();
    let views = widgets::render(&reader, &clock, &all).unwrap();
    assert_eq!(reader.answered() - before, 4);
    assert_eq!(views[6].answer, "All done");
    assert_eq!(views[7].answer, "15:00");
    assert_eq!(views[7].note, "Dentist");
}

#[test]
fn list_and_filter_keep_their_order_and_do_not_leak_deleted_items() {
    let w = World::new("widget-list");
    let clock = utc("10:00");
    let list = w.made(
        "container.add",
        json!({"kind":"task_list","title":"Errands"}),
    );
    for title in ["Tiger", "Sparrow", "Parrot", "Bear"] {
        w.ok(
            "task.add",
            json!({"title":title,"parent_id":list,"due":"2026-06-15"}),
        );
    }
    w.ok("task.add", json!({"title":"Another list"}));
    let filter = w.made(
        "task_filter.add",
        json!({"title":"Due","lists":[list],"due":"today","sort":"name"}),
    );
    let mut draft = sized(Source::List, Some(&list), Size::Medium);
    draft.recipe.parts[0].order = Some(Order::Name);
    let id = w.made(
        "widget.add",
        json!({"title":"Errands","recipe":draft.recipe}),
    );
    let reader = w.reader();
    let placed = reader
        .run(&widgets::PLACED, &Args::new().ids("ids", &[id]))
        .unwrap()
        .rows;
    let saved = &placed[0];
    assert_eq!(reader.all(&widgets::SAVED, &Args::new()).unwrap().len(), 1);
    let a = drawn(&w, &clock, saved);
    assert_eq!(a.answer, "4");
    assert_eq!(a.rows.len(), 3);
    assert_eq!(a.rows[0].text, "Bear");
    assert_eq!(a.rows[0].detail, "Today");
    assert_eq!(a.more, "1 more");
    assert_eq!(a.button.unwrap().target, Target::Add(Some(list.clone())));
    let small = drawn(&w, &clock, &one(Source::List, Some(&list)));
    assert!(small.button.is_none());
    let b = drawn(&w, &clock, &one(Source::Filter, Some(&filter)));
    assert_eq!(b.rows[0].text, "Bear");
    assert_eq!(b.answer, "4");
    w.ok("entity.trash", json!({"id":list}));
    let dead = drawn(&w, &clock, saved);
    assert_eq!(dead.open, Target::Choose);
    assert_eq!(dead.answer, "Deleted. Choose another");
    assert!(!words(&dead).contains("Bear"));
    assert!(!words(&dead).contains("Errands"));
}

#[test]
fn list_counts_and_all_orders_match_the_top_level_reminders_on_the_page() {
    let w = World::new("widget-list-children");
    let list = w.made("container.add", json!({"kind":"task_list","title":"Move"}));
    let parent = w.made("task.add", json!({"parent_id":list,"title":"Pack"}));
    w.ok("task.add", json!({"parent_id":parent,"title":"Books"}));
    let mut card = one(Source::List, Some(&list));
    for order in [
        None,
        Some(Order::Name),
        Some(Order::Priority),
        Some(Order::Date),
    ] {
        card.recipe.parts[0].order = order;
        let view = drawn(&w, &utc("10:00"), &card);
        assert_eq!(view.rows.len(), 1);
        assert_eq!(view.rows[0].text, "Pack");
        assert_eq!(view.answer, "1");
        assert!(view.more.is_empty());
    }
}

#[test]
fn a_goal_shows_its_share_and_money_only_when_amounts_are_on() {
    let w = World::new("widget-goal");
    let account = w.made(
        "account.add",
        json!({"title":"Savings","type":"checking","currency":"USD"}),
    );
    let goal = w.made("goal.add", json!({"id":new_id(&w),"account_id":account,"title":"Trip 2027","target": "80000.00","currency":"USD","starting": "42000.00","by_day":"2026-07-03"}));
    let mut saved = one(Source::Goal, Some(&goal));
    let a = drawn(&w, &utc("10:00"), &saved);
    assert_eq!(a.drawing, Drawing::Ring);
    assert_eq!((a.percent, a.answer.as_str()), (52, "52%"));
    assert_eq!(a.label, "Savings goal");
    assert!(a.note.is_empty());
    assert!(!words(&a).contains("42,000"));
    saved.recipe.show_amounts = true;
    let b = drawn(&w, &utc("10:00"), &saved);
    assert_eq!(b.label, "Trip 2027");
    assert!(b.note.contains("42,000"));
    saved.recipe.parts[0].countdown = Some(Countdown::default());
    let c = drawn(&w, &utc("10:00"), &saved);
    assert_eq!(c.answer, "18 days");
    assert_eq!(c.dots, Some((18, 36)));
}

#[test]
fn a_countdown_runs_to_an_event_and_ticks_the_list_the_member_picked() {
    let w = World::new("widget-countdown");
    let event = w.made(
        "event.add",
        json!({"title":"Goa","timing":"all-day","starts":"2026-07-03","ends":"2026-07-06"}),
    );
    let list = w.made(
        "container.add",
        json!({"kind":"task_list","title":"Packing"}),
    );
    for title in ["Taxi", "Sun cream", "Passports", "Charger"] {
        w.ok("task.add", json!({"title":title,"parent_id":list}));
    }
    let mut saved = sized(Source::Event, Some(&event), Size::Medium);
    saved.recipe.parts[0].countdown.as_mut().unwrap().list_id = Some(list.clone());
    assert!(saved.recipe.valid());
    let view = drawn(&w, &utc("10:00"), &saved);
    assert_eq!(view.ground, "terracotta");
    assert_eq!(label(&view), "Goa in");
    assert_eq!(view.answer, "18 days");
    assert_eq!(view.note, "Fri 3 Jul");
    assert_eq!(view.heading.as_deref(), Some("4 left to do"));
    assert_eq!(view.rows.len(), 3);
    assert!(matches!(
        view.rows[0].button.as_ref().unwrap().target,
        Target::Tick(..)
    ));
    let zone = FireZone::named("UTC").unwrap();
    let day = |now: &str| drawn(&w, &at(&zone, now), &saved);
    let before = day("2026-07-02T09:00:00Z");
    assert_eq!(
        (before.label.as_str(), &*before.answer),
        ("Goa", "Tomorrow")
    );
    assert_eq!(day("2026-07-03T09:00:00Z").answer, "Today");
    assert_eq!(day("2026-07-04T09:00:00Z").answer, "Now");
    assert_eq!(day("2026-07-06T09:00:00Z").answer, "Now");
    assert_eq!(day("2026-07-08T09:00:00Z").answer, "2 days ago");
    assert_eq!(day("2026-01-01T09:00:00Z").dots, Some((36, 36)));
    w.ok("entity.trash", json!({"id":list}));
    assert!(day("2026-06-15T09:00:00Z").heading.is_none());
    w.ok("entity.trash", json!({"id":event}));
    assert_eq!(day("2026-06-15T09:00:00Z").tone, Tone::Quiet);
}

#[test]
fn a_repeating_event_counts_to_its_next_date_and_follows_a_moved_one() {
    let w = World::new("widget-repeat");
    let event = w.made(
        "event.add",
        json!({"title":"Rent day","timing":"all-day","starts":"2025-07-01","rule":"FREQ=MONTHLY"}),
    );
    let saved = one(Source::Event, Some(&event));
    assert_eq!(drawn(&w, &utc("10:00"), &saved).answer, "16 days");
    w.ok("event.edit_occurrence", json!({"id":event,"action":"override","original_start":"2026-07-01","starts":"2026-07-05","title":"Rent late"}));
    let moved = drawn(&w, &utc("10:00"), &saved);
    assert_eq!(moved.answer, "20 days");
    assert_eq!(label(&moved), "Rent late in");
}

#[test]
fn next_up_names_only_what_the_event_is_linked_to() {
    let w = World::new("widget-next");
    let ana = w.made("person.add", json!({"title":"Ana Rao"}));
    w.ok(
        "person.add_date",
        json!({"id":ana,"kind":"birthday","date":"1992-06-15"}),
    );
    let event = w.made("event.add", json!({"title":"Lunch with Ana","timing":"floating","starts":"2026-06-15T11:15","ends":"2026-06-15T12:30","location":"Café Mondegar"}));
    w.ok("event.add_guest", json!({"id":event,"person_id":ana}));
    let task = w.made("task.add", json!({"title":"Print the lease"}));
    w.ok("edge.add", json!({"from":task,"rel":"about","to":event}));
    let saved = sized(Source::Events, None, Size::Medium);
    let view = drawn(&w, &utc("10:40"), &saved);
    assert_eq!(view.answer, "Lunch with Ana");
    assert_eq!(view.label, "In ");
    assert!(view.label_until > 0);
    let rows = view
        .rows
        .iter()
        .map(|r| r.text.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        rows,
        [
            "Ana Rao turns 34 today",
            "Print the lease",
            "Café Mondegar, 11:15"
        ]
    );
    assert_eq!(
        view.button.unwrap().target,
        Target::Directions(event.clone(), "Café Mondegar".into())
    );
    assert_eq!(view.picture.unwrap().initials, "AR");
    let small = one(Source::Events, None);
    let early = drawn(&w, &utc("08:00"), &small);
    assert_eq!((early.label.as_str(), &*early.answer), ("Next", "11:15"));
    let live = drawn(&w, &utc("10:40"), &small);
    assert_eq!((live.label.as_str(), &*live.answer), ("11:15", ""));
    assert!(live.answer_until > 0);
    let during = drawn(&w, &utc("11:30"), &small);
    assert_eq!(during.answer, "12:30");
    assert_eq!(
        drawn(&w, &utc("13:00"), &small).answer,
        "Nothing else today"
    );
}

#[test]
fn medicines_show_each_dose_and_offer_taken_only_when_one_is_due() {
    let w = World::new("widget-doses");
    let id = new_id(&w);
    w.ok("medicine.add", json!({"id":id,"title":"Vitamin D","plan":{"starts_on":"2026-01-01","dose":"one","times":["08:00","14:00","21:00"],"rule":"FREQ=DAILY"}}));
    let saved = one(Source::Medicines, None);
    let rev = || {
        w.vault
            .read(|c| {
                Ok(c.query_row(
                    "SELECT edit_version FROM entity WHERE kind='medicine'",
                    [],
                    |r| r.get::<_, i64>(0),
                )?)
            })
            .unwrap()
    };
    let record = |slot: &str, status: &str| {
        w.ok("medicine.record", json!({"id":id,"expected_rev":rev(),"dose":{"day":"2026-06-15","slot":slot,"status":status,"at":"2026-06-15T08:05:00.000Z"}}));
    };
    let two = drawn(&w, &utc("17:06"), &saved);
    assert_eq!(two.label, "Was due at 08:00");
    assert_eq!(two.spoken, "Vitamin D, was due at 08:00, 2 missed");
    assert_eq!(
        two.doses.iter().map(|d| d.state).collect::<Vec<_>>(),
        [DoseState::Now, DoseState::Due, DoseState::Later]
    );
    record("08:00", "taken");
    let due = drawn(&w, &utc("14:10"), &saved);
    assert_eq!(
        (due.label.as_str(), &*due.answer),
        ("Due at 14:00", "Vitamin D")
    );
    assert!(due.button.is_some());
    assert_eq!(
        due.doses.iter().map(|d| d.state).collect::<Vec<_>>(),
        [DoseState::Taken, DoseState::Now, DoseState::Later]
    );
    assert_eq!(due.doses[0].label, "08");
    assert!(due.refresh.contains(&utc("15:00").now));
    let late = drawn(&w, &utc("15:00"), &saved);
    assert_eq!(late.label, "Was due at 14:00");
    assert_eq!(late.spoken, "Vitamin D, was due at 14:00, 1 missed");
    let waiting = drawn(&w, &utc("13:00"), &saved);
    assert_eq!(waiting.label, "Next at 14:00");
    assert!(waiting.button.is_none());
    record("14:00", "skipped");
    record("21:00", "taken");
    let done = drawn(&w, &utc("21:10"), &saved);
    assert_eq!(done.answer, "None left");
    assert_eq!(done.doses[1].state, DoseState::Skipped);
}

#[test]
fn water_rises_with_what_was_drunk_and_stops_below_the_top() {
    let w = World::new("widget-water");
    let saved = one(Source::Water, None);
    let empty = drawn(&w, &utc("10:00"), &saved);
    assert_eq!((empty.answer.as_str(), empty.percent), ("0 L", 0));
    assert!(empty.empty);
    for n in 0..5 {
        w.ok("water.add", json!({"id":new_id(&w),"at":format!("2026-06-15T09:0{n}:00.000Z"),"offset_min":0,"size":"glass"}));
    }
    let half = drawn(&w, &utc("10:00"), &saved);
    assert_eq!((half.answer.as_str(), half.percent), ("1.25 L", 45));
    for n in 0..9 {
        w.ok("water.add", json!({"id":new_id(&w),"at":format!("2026-06-15T09:1{n}:00.000Z"),"offset_min":0,"size":"glass"}));
    }
    let full = drawn(&w, &utc("10:00"), &saved);
    assert_eq!((full.answer.as_str(), full.percent), ("3.5 L", 90));
    assert!(!words(&full).contains('%'));
}

#[test]
fn birthdays_photos_and_documents_draw_from_live_items_only() {
    let w = World::new("widget-pictures");
    let ravi = w.made("person.add", json!({"title":"Ravi Kumar"}));
    w.ok(
        "person.add_date",
        json!({"id":ravi,"kind":"birthday","date":"1985-06-23"}),
    );
    let view = drawn(&w, &utc("10:00"), &one(Source::Person, Some(&ravi)));
    assert_eq!(
        (view.label.as_str(), &*view.label_tail, &*view.answer),
        ("Ravi Kumar", " turns 41", "8 days")
    );
    assert_eq!(view.picture.as_ref().unwrap().initials, "RK");
    let next = drawn(&w, &utc("10:00"), &one(Source::Birthdays, None));
    assert_eq!(label(&next), label(&view));
    let after = at(&FireZone::named("UTC").unwrap(), "2026-06-24T10:00:00Z");
    assert_eq!(
        drawn(&w, &after, &one(Source::Birthdays, None)).answer,
        "364 days"
    );

    let album = w.made("container.add", json!({"kind":"album","title":"Goa"}));
    let photo = w.made("photo.add", json!({"title":"Shore","blob":"a".repeat(64),"size":5,"media_type":"image/jpeg","form":"photo","taken_at":"2023-06-15T18:00:00.000Z"}));
    w.ok(
        "edge.add",
        json!({"from":album,"rel":"contains","to":photo}),
    );
    let shown = drawn(&w, &utc("10:00"), &one(Source::Album, Some(&album)));
    assert_eq!(
        (&*shown.label, &*shown.label_tail),
        ("Goa", ", 3 years ago")
    );
    assert_eq!(shown.picture.unwrap().photo, photo);
    let memory = drawn(&w, &utc("10:00"), &one(Source::Memories, None));
    assert_eq!(memory.label, "3 years ago");
    assert_eq!(
        memory.open,
        Target::Open(Source::Memories, "2023-06-15".into())
    );
    w.ok("entity.trash", json!({"id":photo}));
    let bare = drawn(&w, &utc("10:00"), &one(Source::Album, Some(&album)));
    assert_eq!(bare.answer, "No photos yet");
    assert!(drawn(&w, &utc("10:00"), &one(Source::Memories, None)).empty);

    let lease = w.made("document.add", json!({"title":"Flat lease.pdf","blob":"b".repeat(64),"size":9,"media_type":"application/pdf"}));
    let page = drawn(&w, &utc("10:00"), &one(Source::Document, Some(&lease)));
    assert_eq!(page.label, "Flat lease");
    assert_eq!(page.picture.unwrap().hash, "b".repeat(64));
}

#[test]
fn a_long_name_is_cut_and_never_the_words_after_it() {
    let w = World::new("widget-long-names");
    let long = "Bartholomew Montgomery-Fitzgerald";
    let id = w.made("person.add", json!({"title":long}));
    w.ok(
        "person.add_date",
        json!({"id":id,"kind":"birthday","date":"1985-06-16"}),
    );
    let view = drawn(&w, &utc("10:00"), &one(Source::Person, Some(&id)));
    assert_eq!((&*view.label, &*view.label_tail), (long, " turns 41"));
    assert_eq!(view.spoken, format!("{long} turns 41 tomorrow"));
    let words = "A long note with plain words. ".repeat(40);
    let note = w.made("note.add", json!({"title":"Plan","body":words}));
    let view = drawn(&w, &utc("10:00"), &one(Source::Note, Some(&note)));
    assert_eq!(view.answer.chars().count(), 400);
    assert!(!view.answer.contains('…'));
}

#[test]
fn spending_says_no_figure_until_amounts_are_on() {
    let w = World::new("widget-spending");
    let currency = w
        .vault
        .read(|c| Ok(c.query_row("SELECT currency FROM vault", [], |r| r.get::<_, String>(0))?))
        .unwrap();
    let account = w.made(
        "account.add",
        json!({"title":"Everyday","type":"checking","currency":currency}),
    );
    let mut saved = one(Source::Spending, None);
    assert_eq!(drawn(&w, &utc("10:00"), &saved).answer, "Nothing spent yet");
    w.ok(
        "transaction.add",
        json!({"account_id":account,"posted_on":"2026-06-15","amount": "200.00", "flow": "out","title":"Shop"}),
    );
    let first = drawn(&w, &utc("10:00"), &saved);
    assert_eq!(first.note, "More than the week before");
    saved.recipe.show_amounts = true;
    let shown = drawn(&w, &utc("10:00"), &saved);
    assert_eq!(shown.note, "Nothing spent the week before");
    saved.recipe.show_amounts = false;
    for (day, minor) in [
        ("2026-06-15", -20_000),
        ("2026-06-10", -100_000),
        ("2026-06-04", -230_000),
        ("2026-06-11", 990_000),
    ] {
        w.ok(
            "transaction.add",
            json!({"account_id":account,"posted_on":day,"amount": centraid_vault::commands::money::magnitude(minor, "USD"), "flow": centraid_vault::commands::money::flow(minor),"title":"Shop"}),
        );
    }
    let view = drawn(&w, &utc("10:00"), &saved);
    assert_eq!(view.note, "Less than the week before");
    assert!(view.answer.is_empty());
    assert!(!words(&view).contains("400") && !words(&view).contains("1,400"));
    assert_eq!(
        view.bars.iter().map(|b| b.value).collect::<Vec<_>>(),
        [0, 100, 0, 0, 0, 0, 40]
    );
    assert_eq!(
        view.bars.iter().map(|b| &*b.label).collect::<String>(),
        "TWTFSSM"
    );
    assert!(view.bars[6].now);
    saved.recipe.show_amounts = true;
    let open = drawn(&w, &utc("10:00"), &saved);
    assert!(open.answer.contains("1,400"));
    assert!(open.note.contains("900") && open.note.ends_with("less than the week before"));
}

#[test]
fn future_contact_advances_only_at_its_start_and_tracks_trash() {
    use centraid_domain::{apps::people, chat_query};
    use centraid_vault::commands::touch::last_contacted;
    let w = World::new("contact-at");
    let id = w.made("person.add", json!({"title":"Ada"}));
    let log = |starts: &str| {
        w.made(
            "touch.add",
            json!({"people":[id],"kind":"Call","starts":starts}),
        )
    };
    let past = "2026-06-01T10:00:00.000Z";
    let now = "2026-06-15T10:00:00.000Z";
    let future = "2026-06-22T10:00:00.000Z";
    let check = |when: &str, expected: Option<&str>| {
        let ms = parse_instant_ms(when).unwrap();
        let args = Args::new().int("now", ms);
        let roster = w.reader().all(&people::ROSTER, &args).unwrap();
        let person = roster.iter().find(|p| p.id == id).unwrap();
        assert_eq!(person.last_touch_at.as_deref(), expected);
        let detail = w
            .reader()
            .run(&people::BY_ID, &args.text("id", &id))
            .unwrap();
        assert_eq!(detail.rows[0].last_touch_at.as_deref(), expected);
        w.vault
            .read(|conn| {
                assert_eq!(last_contacted(conn, &id, when)?.as_deref(), expected);
                let key = centraid_vault::id::parse_id_bytes(&id)?;
                let (_, read) = chat_query::card("person", key.to_vec(), Some(ms)).unwrap();
                let facts: String =
                    conn.query_row(&read.sql, rusqlite::params![ms, key, "person"], |r| {
                        r.get(1)
                    })?;
                assert_eq!(facts.contains("last contact:"), expected.is_some());
                if let Some(instant) = expected {
                    assert!(facts.contains(instant), "{facts}");
                }
                Ok(())
            })
            .unwrap();
    };
    let later = log(future);
    check(now, None);
    let earlier = log(past);
    check(now, Some(past));
    check(future, Some(future));
    w.ok("entity.trash", json!({"id":earlier}));
    check(now, None);
    w.ok("entity.restore", json!({"id":earlier}));
    check(now, Some(past));
    w.ok("entity.trash", json!({"id":later}));
    check(future, Some(past));
}

#[test]
fn stay_in_touch_names_the_person_furthest_past_their_gap() {
    let w = World::new("widget-touch");
    let person = |name: &str, cadence: i64, spoken: &str| {
        let id = w.made("person.add", json!({"title":name}));
        w.ok(
            "person.save_contact_point",
            json!({"id":id,"kind":"phone","value":"+91 98200 00000"}),
        );
        w.ok("person.edit", json!({"id":id,"cadence_days":cadence}));
        w.ok(
            "touch.add",
            json!({"people":[id],"starts":spoken,"kind":"Call"}),
        );
        id
    };
    person("Ana", 30, "2026-06-01T10:00:00.000Z");
    let amma = person("Amma", 14, "2026-05-24T10:00:00.000Z");
    w.ok(
        "touch.add",
        json!({"people":[amma],"starts":"2026-07-01T10:00:00Z","kind":"Call"}),
    );
    let view = drawn(&w, &utc("10:00"), &one(Source::Touch, None));
    assert_eq!(view.label, "Amma", "{view:?}");
    assert_eq!(view.note, "3 weeks since you last spoke");
    assert_eq!(
        view.button.unwrap().target,
        Target::Call(amma, "+919820000000".into())
    );
}

#[test]
fn a_mix_puts_every_part_on_one_row_and_keeps_one_button() {
    let w = World::new("widget-mix");
    let person = w.made("person.add", json!({"title":"Ravi"}));
    w.ok(
        "person.add_date",
        json!({"id":person,"kind":"birthday","date":"--06-23"}),
    );
    let note = w.made("note.add", json!({"title":"Packing","body":"Tickets"}));
    let recipe = Recipe {
        layout: Layout::Mix,
        size: Size::Large,
        parts: vec![
            Part::new(Source::Note, Some(note.clone())),
            Part::new(Source::Person, Some(person)),
            Part::new(Source::Water, None),
            Part::new(Source::Reminders, None),
        ],
        ..Recipe::single(Part::new(Source::Water, None))
    };
    let saved = Saved::preview("Trip".into(), recipe);
    let view = drawn(&w, &utc("10:00"), &saved);
    assert_eq!((view.drawing, view.ground), (Drawing::Rows, "teal"));
    let rows = view
        .rows
        .iter()
        .map(|r| (r.detail.as_str(), r.text.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(
        rows,
        [
            ("Note", "Packing"),
            ("8 days", "Ravi’s birthday"),
            ("Water", "0 L")
        ]
    );
    assert!(matches!(view.button.unwrap().target, Target::Glass(..)));
    w.ok("entity.trash", json!({"id":note}));
    assert_eq!(
        drawn(&w, &utc("10:00"), &saved).rows[0].text,
        "Choose another"
    );
}

#[test]
fn a_birthday_shows_once_when_two_widgets_ask_for_it() {
    let w = World::new("widget-twice");
    let ana = w.made("person.add", json!({"title":"Ana Díaz"}));
    w.ok(
        "person.add_date",
        json!({"id":ana,"kind":"birthday","date":"1991-06-17"}),
    );
    let week = Saved::preview("This week".into(), widgets::week());
    let clock = utc("10:00");
    let alone = drawn(&w, &clock, &week);
    assert_eq!(alone.rows.len(), 1, "{alone:?}");
    let both = [one(Source::Birthdays, None), week];
    let reader = w.reader();
    let together = widgets::render(&reader, &clock, &both).unwrap();
    assert_eq!(together[1], alone);
    let ready = widgets::ready(&reader, &clock).unwrap();
    assert_eq!(ready.last().unwrap().1, alone);
}

#[test]
fn week_hides_unselected_calendars_and_skips_past_events() {
    let w = World::new("widget-week");
    let zone = FireZone::named("America/New_York").unwrap();
    let hidden = w.made("container.add", json!({"kind":"calendar","title":"Work"}));
    let calendars = [hidden.clone()];
    let clock = Clock {
        hidden: &calendars,
        ..at(&zone, "2026-06-15T10:00:00Z")
    };
    for (title, day) in [
        ("Done", "2026-06-14"),
        ("Tomorrow", "2026-06-16"),
        ("Next month", "2026-07-15"),
    ] {
        w.ok(
            "event.add",
            json!({"title":title,"timing":"all-day","starts":day}),
        );
    }
    w.ok("event.add", json!({"title":"Hidden","timing":"floating","starts":"2026-06-15T13:30","calendar_id":hidden}));
    let result = drawn(
        &w,
        &clock,
        &Saved::preview("This week".into(), widgets::week()),
    );
    assert_eq!(result.rows.len(), 1, "{result:?}");
    assert_eq!(result.rows[0].text, "Tomorrow");
    assert_eq!(result.rows[0].detail, "Tomorrow");
}

#[test]
fn renamed_moved_and_skipped_occurrences_use_the_same_calendar_day() {
    let w = World::new("widget-occurrences");
    let series = w.made("event.add", json!({"title":"Daily","timing":"floating","starts":"2026-06-12T11:00","ends":"2026-06-12T12:00","rule":"FREQ=DAILY;COUNT=5"}));
    let saved = one(Source::Events, None);
    let display = || drawn(&w, &utc("10:00"), &saved);
    w.ok("event.edit_occurrence", json!({"id":series,"action":"override","original_start":"2026-06-15T11:00","title":"Coffee"}));
    assert_eq!(display().note, "Coffee");
    w.ok(
        "event.edit_occurrence",
        json!({"id":series,"action":"skip","original_start":"2026-06-15T11:00"}),
    );
    assert_eq!(display().label, "Tomorrow");
    w.ok("event.edit_occurrence", json!({"id":series,"action":"override","original_start":"2026-06-16T11:00","starts":"2026-06-15T13:00","title":"Early"}));
    let moved = display();
    assert_eq!((moved.note.as_str(), &*moved.answer), ("Early", "13:00"));
}

#[test]
fn cards_made_ahead_cover_today_and_tomorrow_without_repeating_one() {
    let w = World::new("widget-ahead");
    w.ok("event.add", json!({"title":"Dentist","timing":"floating","starts":"2026-06-15T15:00","ends":"2026-06-15T15:30"}));
    let id = w.made(
        "widget.add",
        json!({"title":"Next","recipe":one(Source::Events, None).recipe}),
    );
    let clock = utc("10:00");
    let cards = w
        .vault
        .read(|c| {
            let saved = centraid_domain::read::door::run_on(
                c,
                &widgets::PLACED,
                &Args::new().ids("ids", &[id]),
            )
            .unwrap()
            .rows;
            Ok(widgets::render_on(c, &clock, &saved, true).unwrap())
        })
        .unwrap()
        .remove(0);
    assert_eq!(cards[0].0, 0, "the card that is true now has no start");
    let seen = cards
        .iter()
        .map(|(from, view)| {
            (
                (from.max(&clock.now) - clock.now) / 60_000,
                view.answer.as_str(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        seen,
        [
            (0, "15:00"),
            (240, ""),
            (300, "15:30"),
            (330, "Nothing else today")
        ]
    );
}

#[test]
fn ready_widgets_come_from_the_vault_in_a_fixed_number_of_reads() {
    let w = World::new("widget-ready");
    let reader = w.reader();
    let clock = utc("10:00");
    let sources = |found: &[(Recipe, Widget)]| {
        found
            .iter()
            .filter(|(recipe, _)| recipe.layout == Layout::Single)
            .map(|(recipe, _)| recipe.parts[0].source)
            .collect::<Vec<_>>()
    };
    assert!(sources(&widgets::ready(&reader, &clock).unwrap()).is_empty());
    let note = w.made("note.add", json!({"title":"","body":"Passports"}));
    for n in 0..40 {
        w.ok(
            "event.add",
            json!({"title":format!("Trip {n}"),"timing":"all-day","starts":"2026-08-01"}),
        );
    }
    let before = reader.answered();
    let found = widgets::ready(&reader, &clock).unwrap();
    assert!(reader.answered() - before <= 3);
    assert_eq!(sources(&found), [Source::Event, Source::Note]);
    assert_eq!(
        found
            .iter()
            .find(|(r, _)| r.parts[0].source == Source::Note)
            .unwrap()
            .0
            .parts[0]
            .item_id
            .as_deref(),
        Some(note.as_str())
    );
}

fn shipped(key: &str) -> Saved {
    widgets::shipped(key).unwrap()
}

const READY: [&str; 7] = [
    "today/small",
    "today/medium",
    "today/large",
    "reminders/small",
    "reminders/medium",
    "health/small",
    "next",
];

#[test]
fn health_shows_a_medicine_due_now_then_water_then_sleep() {
    let w = World::new("widget-health");
    let health = |time: &str| {
        let view = drawn(&w, &utc(time), &shipped("health/small"));
        (view.label.clone(), view.answer.clone(), view)
    };
    let (label, answer, nothing) = health("07:00");
    assert_eq!((&*label, &*answer), ("Health", "Open Centraid"));
    assert_eq!(nothing.open, Target::Health);
    assert!(nothing.button.is_none());

    let id = new_id(&w);
    w.ok("medicine.add", json!({"id":id,"title":"Vitamin D","plan":{"starts_on":"2026-01-01","dose":"one","times":["08:00","21:00"],"rule":"FREQ=DAILY"}}));
    assert_eq!(health("07:00").0, "Next at 08:00");
    w.ok(
        "measurement.add",
        json!({"day":"2026-06-15","metric":"sleep_min","value":430}),
    );
    assert_eq!(health("07:00").0, "Slept");
    w.ok(
        "water.add",
        json!({"id":new_id(&w),"at":"2026-06-13T09:00:00.000Z","offset_min":0,"size":"glass"}),
    );
    let (label, answer, water) = health("07:00");
    assert_eq!((&*label, &*answer), ("Water", "0 L"));
    assert!(matches!(
        water.button.as_ref().unwrap().target,
        Target::Glass(_, 0)
    ));
    assert!(water.refresh.contains(&utc("08:00").now));

    let (label, answer, due) = health("08:00");
    assert_eq!((&*label, &*answer), ("Due at 08:00", "Vitamin D"));
    assert!(matches!(due.button.unwrap().target, Target::Taken(..)));
    assert_eq!(health("20:59").0, "Was due at 08:00");
    let rev = w
        .vault
        .read(|c| {
            Ok(c.query_row(
                "SELECT edit_version FROM entity WHERE kind='medicine'",
                [],
                |r| r.get::<_, i64>(0),
            )?)
        })
        .unwrap();
    w.ok("medicine.record", json!({"id":id,"expected_rev":rev,"dose":{"day":"2026-06-15","slot":"08:00","status":"taken","at":"2026-06-15T08:05:00.000Z"}}));
    assert_eq!(health("08:10").0, "Water");
    assert_eq!(health("21:00").0, "Due at 21:00");

    let later = at(&FireZone::named("UTC").unwrap(), "2026-06-20T07:00:00Z");
    assert_eq!(
        drawn(&w, &later, &shipped("health/small")).label,
        "Slept, Monday",
        "water leaves a week after the last glass"
    );
}

#[test]
fn whats_next_is_todays_event_then_the_reminders_then_tomorrow() {
    let w = World::new("widget-next");
    let said = |time: &str| drawn(&w, &utc(time), &shipped("next")).spoken;
    assert_eq!(said("10:00"), "Next up. Nothing else today");
    w.ok("event.add", json!({"title":"Standup","timing":"floating","starts":"2026-06-16T09:30","ends":"2026-06-16T10:00"}));
    assert_eq!(said("10:00"), "Standup, tomorrow at 09:30");
    w.ok(
        "task.add",
        json!({"title":"Pay rent","due":"2026-06-15T18:05"}),
    );
    assert_eq!(
        said("10:00"),
        drawn(&w, &utc("10:00"), &shipped("reminders/small")).spoken
    );
    w.ok("event.add", json!({"title":"Dentist","timing":"floating","starts":"2026-06-15T15:00","ends":"2026-06-15T15:30"}));
    assert_eq!(said("10:00"), "Dentist at 15:00");
    assert_ne!(said("16:00"), "Dentist at 15:00");
}

#[test]
fn ready_widgets_need_no_choice_and_one_read_however_much_there_is() {
    let w = World::new("widget-shipped");
    let all = READY.map(shipped);
    let reader = w.reader();
    let reads = |all: &[Saved]| {
        let before = reader.answered();
        let views = widgets::render(&reader, &utc("10:00"), all).unwrap();
        (views, reader.answered() - before)
    };
    let (empty, first) = reads(&all);
    assert_eq!(first, 1);
    for (saved, view) in all.iter().zip(&empty) {
        assert_eq!(view.size, saved.recipe.size, "{}", saved.id);
        assert_ne!(view.open, Target::Choose, "{}", saved.id);
        assert!(!view.spoken.is_empty(), "{}", saved.id);
    }
    for n in 0..30 {
        w.ok(
            "task.add",
            json!({"title":format!("Task {n}"),"due":"2026-06-15"}),
        );
        w.ok("event.add", json!({"title":format!("Event {n}"),"timing":"floating","starts":"2026-06-15T15:00","ends":"2026-06-15T15:30"}));
    }
    let (full, more) = reads(&all);
    assert_eq!(more, 2, "one more for what is near the next event");
    assert_eq!(full[3].rows.len(), 3);
    assert!(widgets::shipped("today/huge").is_none());
}

#[test]
fn ready_widgets_never_show_the_cycle_the_locker_or_a_figure() {
    let w = World::new("widget-private");
    let all = READY.map(shipped);
    let draw = || widgets::render(&w.reader(), &utc("10:00"), &all).unwrap();
    let before = draw();
    for day in ["2026-04-20", "2026-05-18", "2026-06-15"] {
        w.ok(
            "cycle_day.add",
            json!({"id":new_id(&w),"day":day,"bleeding":"light","note":"Private marker"}),
        );
    }
    assert_eq!(draw(), before);
    let account = w.made(
        "account.add",
        json!({"title":"Savings","type":"checking","currency":"USD"}),
    );
    w.ok("transaction.add_repeat", json!({"id":new_id(&w),"account_id":account,"term":{"mode":"ask","starts_on":"2026-06-15","rrule":"FREQ=MONTHLY","payment":{"title":"Rent","amount": "3141.59", "flow": "out"}}}));
    let after = draw();
    assert!(words(&after[2]).contains("Rent"), "{:?}", after[2]);
    for view in &after {
        assert!(!words(view).contains("141"), "{}", words(view));
    }
    for read in widgets::dependencies() {
        assert!(
            read.tables()
                .all(|table| !table.starts_with("cycle") && !table.starts_with("locker"))
        );
    }
}

#[test]
fn an_all_day_event_stays_through_its_last_day() {
    let w = World::new("widget-all-day");
    let next = || drawn(&w, &utc("12:00"), &shipped("today/small"));
    for (starts, ends, rule) in [
        ("2026-06-15", "2026-06-15", None),
        ("2026-06-13", "2026-06-15", None),
        ("2026-06-01", "2026-06-02", Some("FREQ=WEEKLY;BYDAY=SU")),
    ] {
        let mut input = json!({"title":"Leave","timing":"all-day","starts":starts,"ends":ends});
        if let Some(rule) = rule {
            input["rule"] = json!(rule);
        }
        let id = w.made("event.add", input);
        assert_eq!(next().note, "Leave", "{starts} to {ends}");
        w.ok("entity.trash", json!({"ids":[id]}));
    }
    w.ok(
        "event.add",
        json!({"title":"Leave","timing":"all-day","starts":"2026-06-12","ends":"2026-06-14"}),
    );
    assert!(next().empty);
}

#[test]
fn my_day_keeps_what_is_still_running_at_midnight_and_drops_what_ended() {
    let w = World::new("widget-overnight");
    let zone = FireZone::named("Asia/Kolkata").unwrap();
    let clock = at(&zone, "2026-06-14T18:31:00Z");
    for (title, starts, ends, shown) in [
        ("Late shift", "2026-06-14T23:30", "2026-06-15T00:30", true),
        (
            "Done at midnight",
            "2026-06-14T23:30",
            "2026-06-15T00:00",
            false,
        ),
        (
            "Flight",
            "2026-06-14T18:00:00Z",
            "2026-06-14T18:45:00Z",
            true,
        ),
        (
            "Landed",
            "2026-06-14T18:00:00Z",
            "2026-06-14T18:30:00Z",
            false,
        ),
        (
            "Long stay",
            "2026-05-31T18:00:00Z",
            "2026-06-14T20:00:00Z",
            true,
        ),
        ("Long visit", "2026-06-01T12:00", "2026-06-15T00:00", false),
        ("Day trip", "2026-06-14", "2026-06-15", true),
    ] {
        let mut input = json!({"title":title,"starts":starts,"ends":ends});
        if starts.ends_with('Z') {
            input["zone"] = json!("Asia/Kolkata");
        }
        let id = w.made("event.add", input);
        let view = drawn(&w, &clock, &shipped("today/small"));
        assert_eq!(view.note == title, shown, "{title}: {view:?}");
        w.ok("entity.trash", json!({"ids":[id]}));
    }
}
