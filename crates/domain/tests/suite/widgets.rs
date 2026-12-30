use super::common::World;
use centraid_domain::apps::widgets::{self, Clock, Saved, Target};
use centraid_domain::read::Args;
use centraid_vault::commands::widget::{Layout, MORNING, Order, Part, Recipe, Size, Source};
use centraid_vault::time::{FireZone, recurrence::parse_instant_ms};
use serde_json::json;

fn clock(zone: &FireZone) -> Clock<'_> {
    Clock {
        now: parse_instant_ms("2026-06-15T10:00:00Z").unwrap(),
        zone,
        twelve: false,
        hidden: &[],
    }
}
fn single(source: Source, id: String) -> Saved {
    Saved::preview(
        "Mine".into(),
        Recipe {
            size: Size::Small,
            layout: Layout::Single,
            parts: vec![Part::new(source, Some(id))],
            show_amounts: false,
        },
    )
}

#[test]
fn one_read_for_every_morning_size_order_amounts_and_empty_parts() {
    let w = World::new("morning");
    let zone = FireZone::named("UTC").unwrap();
    let clock = clock(&zone);
    let reader = w.reader();
    let mut saved = Saved::preview(
        "Morning".into(),
        Recipe {
            size: Size::Large,
            layout: Layout::Morning,
            parts: MORNING.map(|s| Part::new(s, None)).to_vec(),
            show_amounts: false,
        },
    );
    let empty = widgets::render(&reader, &clock, &saved).unwrap();
    assert_eq!(empty.lines.len(), 1);
    assert_eq!(empty.lines[0].source, Source::Water);
    w.ok("event.propose",json!({"title":"Lunch","timing":"floating","starts":"2026-06-08T10:30","ends":"2026-06-08T11:00","rule":"FREQ=WEEKLY"}));
    w.ok("medicine.add",json!({"id":w.vault.ids().next(),"name":"Daily","plan":{"starts_on":"2026-01-01","dose":"one","times":["08:00","14:00"],"rule":"FREQ=DAILY"}}));
    let person = w.made("person.add", json!({"title":"Ana"}));
    w.ok(
        "person.add_date",
        json!({"id":person,"kind":"birthday","date":"1992-06-15"}),
    );
    let account = w.made(
        "account.add",
        json!({"title":"Savings","type":"checking","currency":"USD"}),
    );
    w.ok("txn.add_repeat",json!({"id":w.vault.ids().next(),"account_id":account,"term":{"mode":"ask","starts_on":"2026-06-16","rrule":"FREQ=MONTHLY","payment":{"title":"Rent","amount_minor":-314159}}}));
    w.ok(
        "task.add",
        json!({"title":"Electricity","due":"2026-06-15"}),
    );
    saved.recipe.parts[5].off = true;
    let before = reader.answered();
    let result = widgets::render(&reader, &clock, &saved).unwrap();
    assert_eq!(reader.answered() - before, 1);
    assert_eq!(
        result.lines.iter().map(|l| l.source).collect::<Vec<_>>(),
        &MORNING[..5],
        "{result:?}"
    );
    assert!(result.spoken.contains("Lunch"));
    assert!(result.spoken.contains("Ana turns 34"));
    assert!(!result.spoken.contains("141"));
    assert!(result.lines[3].detail.is_empty());
    assert!(matches!(
        result.lines[1].button.as_ref().unwrap().target,
        Target::Taken(..)
    ));
    assert!(result.refresh.windows(2).all(|w| w[0] < w[1]));
    assert!(result.refresh.len() >= 4);
    saved.recipe.size = Size::Medium;
    let middle = widgets::render(&reader, &clock, &saved).unwrap();
    assert_eq!(middle.more, "2 more");
    saved.recipe.size = Size::Small;
    saved.recipe.parts.reverse();
    saved.recipe.show_amounts = true;
    let small = widgets::render(&reader, &clock, &saved).unwrap();
    assert_eq!(small.lines[0].source, Source::Reminders);
    assert_eq!(small.lines.len(), 2);
    assert!(small.spoken.contains("Rent"));
    assert!(small.spoken.contains("141"));
    assert_eq!(small.more, "3 more");
}

#[test]
fn list_and_filter_use_saved_order_live_sources_and_do_not_leak_deleted_items() {
    let w = World::new("widget-list");
    let zone = FireZone::named("UTC").unwrap();
    let reader = w.reader();
    let list = w.made(
        "container.create",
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
        "task_filter.create",
        json!({"title":"Due","lists":[list],"due":"today","sort":"name"}),
    );
    let mut draft = single(Source::List, list.clone());
    draft.recipe.parts[0].order = Some(Order::Name);
    let id = w.made(
        "vault.add_item",
        json!({"title":"Errands","recipe":draft.recipe}),
    );
    let placed = reader
        .run(&widgets::PLACED, &Args::new().ids("ids", &[id]))
        .unwrap()
        .rows;
    let saved = &placed[0];
    assert_eq!(reader.all(&widgets::SAVED, &Args::new()).unwrap().len(), 1);
    let a = widgets::render(&reader, &clock(&zone), saved).unwrap();
    assert_eq!(a.lines[0].text, "Bear");
    assert_eq!(a.more, "2 more");
    assert_eq!(a.button.unwrap().target, Target::Add(Some(list.clone())));
    let b = widgets::render(&reader, &clock(&zone), &single(Source::Filter, filter)).unwrap();
    assert_eq!(b.lines[0].text, "Bear");
    assert_eq!(b.subtitle, "4 to do");
    w.ok("entity.trash", json!({"id":list}));
    let dead = widgets::render(&reader, &clock(&zone), saved).unwrap();
    assert_eq!(dead.open, Target::Choose);
    assert!(!dead.spoken.contains("Bear"));
    assert!(!dead.spoken.contains("Errands"));
}

#[test]
fn goal_amounts_off_strips_the_progress_value_and_the_spoken_amount() {
    let w = World::new("widget-goal");
    let zone = FireZone::named("UTC").unwrap();
    let account = w.made(
        "account.add",
        json!({"title":"Savings","type":"checking","currency":"USD"}),
    );
    let goal=w.made("goal.add",json!({"id":w.vault.ids().next(),"account_id":account,"title":"Trip","target_minor":8000000,"currency":"USD","starting_minor":4200000}));
    let mut saved = single(Source::Goal, goal);
    let a = widgets::render(&w.reader(), &clock(&zone), &saved).unwrap();
    assert!(a.lines[0].percent.is_none());
    assert!(!a.lines[0].text.chars().any(char::is_numeric));
    assert!(!a.lines[0].detail.chars().any(char::is_numeric));
    assert!(!a.spoken.chars().any(char::is_numeric));
    saved.recipe.show_amounts = true;
    let b = widgets::render(&w.reader(), &clock(&zone), &saved).unwrap();
    assert_eq!(b.lines[0].percent, Some(52));
    assert!(b.lines[0].text.contains("42,000"));
    assert!(b.lines[0].detail.contains("80,000"));
    assert!(b.spoken.contains("52 percent saved"));
}

#[test]
fn named_parts_are_read_together_and_album_uses_only_a_live_photo() {
    let w = World::new("widget-note-photo");
    let zone = FireZone::named("UTC").unwrap();
    let c = clock(&zone);
    let person = w.made("person.add", json!({"title":"Ravi"}));
    w.ok(
        "person.add_date",
        json!({"id":person,"kind":"birthday","date":"--06-23"}),
    );
    let note = w.made(
        "note.create",
        json!({"title":"Packing","body":"Get tickets\nSunglasses"}),
    );
    let album = w.made("container.create", json!({"kind":"album","title":"Goa"}));
    let photo=w.made("photo.add",json!({"title":"Shore","blob":"a".repeat(64),"size":5,"media_type":"image/jpeg","form":"photo"}));
    w.ok(
        "edge.add",
        json!({"from":album,"rel":"contains","to":photo}),
    );
    let recipe = Recipe {
        layout: Layout::Mix,
        size: Size::Medium,
        show_amounts: false,
        parts: vec![
            Part::new(Source::Note, Some(note)),
            Part::new(Source::Person, Some(person)),
            Part::new(Source::Album, Some(album)),
        ],
    };
    let preview = Saved::preview("Trip".into(), recipe);
    let r = w.reader();
    let first = widgets::render(&r, &c, &preview).unwrap();
    assert_eq!(r.answered(), 1);
    assert!(first.spoken.contains("Get tickets"));
    assert!(first.spoken.contains("8 days"));
    assert!(first.spoken.contains("Tue 23 Jun"));
    assert_eq!(first.lines[2].photo.as_ref(), Some(&photo));
    w.ok("entity.trash", json!({"id":photo}));
    let second = widgets::render(&r, &c, &preview).unwrap();
    assert!(second.lines[2].photo.is_none());
}

#[test]
fn week_hides_unselected_calendars_and_skips_past_events() {
    let w = World::new("widget-week");
    let zone = FireZone::named("America/New_York").unwrap();
    let hidden = w.made(
        "container.create",
        json!({"kind":"calendar","title":"Work"}),
    );
    let mut c = clock(&zone);
    let calendars = [hidden.clone()];
    c.hidden = &calendars;
    for (title, day) in [
        ("Done", "2026-06-14"),
        ("Tomorrow", "2026-06-16"),
        ("Next month", "2026-07-15"),
    ] {
        w.ok(
            "event.propose",
            json!({"title":title,"timing":"all-day","starts":day}),
        );
    }
    w.ok("event.propose",json!({"title":"Hidden","timing":"floating","starts":"2026-06-15T13:30","calendar_id":hidden}));
    let preview = Saved::preview(
        "This week".into(),
        Recipe {
            layout: Layout::Week,
            size: Size::Medium,
            show_amounts: false,
            parts: vec![
                Part::new(Source::Events, None),
                Part::new(Source::Birthdays, None),
            ],
        },
    );
    let result = widgets::render(&w.reader(), &c, &preview).unwrap();
    assert_eq!(result.lines.len(), 1, "{result:?}");
    assert_eq!(result.lines[0].text, "Tomorrow");
}

#[test]
fn renamed_moved_and_skipped_occurrences_use_the_same_calendar_day() {
    let w = World::new("widget-occurrences");
    let zone = FireZone::named("UTC").unwrap();
    let series = w.made("event.propose",json!({"title":"Daily","timing":"floating","starts":"2026-06-12T11:00","ends":"2026-06-12T12:00","rule":"FREQ=DAILY"}));
    let saved = Saved::preview(
        "Agenda".into(),
        Recipe {
            size: Size::Large,
            layout: Layout::Single,
            parts: vec![Part::new(Source::Events, None)],
            show_amounts: false,
        },
    );
    let display = || widgets::render(&w.reader(), &clock(&zone), &saved).unwrap();
    w.ok("event.edit_occurrence",json!({"id":series,"action":"override","original_start":"2026-06-15T11:00","title":"Coffee"}));
    let renamed = display();
    assert_eq!(renamed.lines.len(), 1);
    assert_eq!(renamed.lines[0].text, "Coffee");
    w.ok(
        "event.edit_occurrence",
        json!({"id":series,"action":"skip","original_start":"2026-06-15T11:00"}),
    );
    assert!(display().lines.is_empty());
    w.ok("event.edit_occurrence",json!({"id":series,"action":"override","original_start":"2026-06-16T11:00","starts":"2026-06-15T13:00","title":"Early"}));
    let moved = display();
    assert_eq!(moved.lines.len(), 1);
    assert_eq!(moved.lines[0].text, "Early");
}

#[test]
fn a_morning_recipe_on_a_later_page_still_hides_the_starter_until_trashed() {
    let w = World::new("second-page");
    let has = || {
        w.reader()
            .run(&widgets::HAS_MORNING, &Args::new())
            .unwrap()
            .rows[0]
    };
    let first =
        json!({"layout":"single","size":"small","parts":[{"source":"water","style":"number"}]});
    for n in 0..50 {
        w.ok(
            "vault.add_item",
            json!({"title":format!("Glass {n}"),"recipe":first}),
        );
    }
    assert!(!has());
    let recipe = Recipe {
        layout: Layout::Morning,
        size: Size::Large,
        parts: MORNING.map(|s| Part::new(s, None)).to_vec(),
        show_amounts: false,
    };
    let id = w.made("vault.add_item", json!({"title":"Dawn","recipe":recipe}));
    let page = w.reader().run(&widgets::SAVED, &Args::new()).unwrap();
    assert!(page.next.is_some());
    assert!(page.rows.iter().all(|r| r.id != id));
    assert!(has());
    w.ok("entity.trash", json!({"id":id}));
    assert!(!has());
}

#[test]
fn list_counts_and_all_orders_match_the_top_level_reminders_on_the_page() {
    let w = World::new("widget-list-children");
    let zone = FireZone::named("UTC").unwrap();
    let list = w.made(
        "container.create",
        json!({"kind":"task_list","title":"Move"}),
    );
    let parent = w.made("task.add", json!({"parent_id":list,"title":"Pack"}));
    w.ok("task.add", json!({"parent_id":parent,"title":"Books"}));
    let mut card = single(Source::List, list);
    let r = w.reader();
    for order in [
        None,
        Some(Order::Name),
        Some(Order::Priority),
        Some(Order::Date),
    ] {
        card.recipe.parts[0].order = order;
        let view = widgets::render(&r, &clock(&zone), &card).unwrap();
        assert_eq!(view.lines.len(), 1);
        assert_eq!(view.lines[0].text, "Pack");
        assert_eq!(view.subtitle, "1 to do");
        assert!(view.more.is_empty());
    }
}
