//! The room runtime: selectors, the shared text field, keep-my-place and reload-on-write, driven
//! through the same `RoomEvent`s a shell sends.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::notes;
use centraid_domain::read::Args;
use centraid_screens::room::blocks;
use centraid_screens::room::form::{self, Save};
use centraid_screens::room::frame::{room, split_filters};
use centraid_screens::room::selector::{Act, Handler};
use centraid_screens::room::{
    Build, Done, Door, Event, Input, Outcome, Refusal, Refused, Registry, RoomError, RoomScreen,
    Rooms, Shown, snapshot,
};
use serde_json::json;

#[derive(Default)]
struct Recorder {
    acts: Mutex<Vec<String>>,
    undone: Mutex<u32>,
    refuse: Mutex<bool>,
    refuse_undo: Mutex<bool>,
    no_op: Mutex<bool>,
    read_calls: AtomicUsize,
    search_reply: Mutex<Option<centraid_search::runner::Status>>,
    locker_open: AtomicBool,
    undo_generation: AtomicU64,
    reader_path: Mutex<Option<PathBuf>>,
    alerts: Mutex<centraid_screens::kit::permission::AlertFacts>,
}

impl Door for Recorder {
    fn undo_generation(&self) -> u64 {
        self.undo_generation.load(Ordering::SeqCst)
    }

    fn act(&self, act: &Act) -> Result<Done, Refused> {
        if *self.refuse.lock().unwrap() {
            return Err(Refused("That note changed. Reload.".to_owned()));
        }
        self.acts.lock().unwrap().push(act.name.clone());
        if *self.no_op.lock().unwrap() {
            return Ok(Done {
                sentence: "Nothing changed".to_owned(),
                undo: false,
                supersedes_undo: false,
                output: None,
            });
        }
        self.undo_generation.fetch_add(1, Ordering::SeqCst);
        Ok(Done {
            sentence: "Note moved to trash".to_owned(),
            undo: true,
            supersedes_undo: true,
            output: None,
        })
    }

    fn undo(&self) -> Result<Done, Refused> {
        if *self.refuse_undo.lock().unwrap() {
            return Err(Refused("That record changed. Try again.".to_owned()));
        }
        *self.undone.lock().unwrap() += 1;
        Ok(Done {
            sentence: "Back where it was".to_owned(),
            undo: false,
            supersedes_undo: false,
            output: None,
        })
    }

    fn now_ms(&self) -> i64 {
        0
    }

    fn alert_facts(&self) -> centraid_screens::kit::permission::AlertFacts {
        self.alerts.lock().unwrap().clone()
    }

    fn locker_unlocked(&self) -> bool {
        self.locker_open.load(Ordering::Relaxed)
    }

    fn search_latest(
        &self,
        _: &centraid_search::runner::Job,
    ) -> Option<centraid_search::runner::Status> {
        self.search_reply.lock().unwrap().clone()
    }

    fn reader(&self) -> Result<centraid_domain::read::Reader, Refused> {
        self.read_calls.fetch_add(1, Ordering::Relaxed);
        let path = self.reader_path.lock().unwrap().clone();
        match path {
            Some(path) => centraid_domain::read::Reader::open(path)
                .map_err(|error| Refused(error.to_string())),
            None => Err(Refused("read fixture unavailable".to_owned())),
        }
    }
}

const NOTES: [(&str, &str); 3] = [("n1", "Bread"), ("n2", "Banana bread"), ("n3", "Taxes")];

struct List;

impl RoomScreen for List {
    fn key(&self) -> String {
        "notes".to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        b.read(&notes::TRASH.decl);
        let term = b.ui.search_term().to_lowercase();
        let starred_only = b.ui.is_filtered("filter/starred");
        let shown: Vec<_> = NOTES
            .iter()
            .filter(|(id, title)| {
                title.to_lowercase().contains(&term) && (!starred_only || *id == "n1")
            })
            .collect();
        b.ui.list(shown.iter().map(|(id, _)| (*id).to_owned()));
        let mut rows = Vec::new();
        for (id, title) in shown {
            let row = blocks::row(
                &mut b.sel,
                &format!("row/{id}"),
                title,
                Handler::Open(format!("note/{id}")),
            )
            .swipe(
                &mut b.sel,
                &format!("row/{id}/trash"),
                "Move to trash",
                Handler::Act(Act::new("entity.trash", json!({ "ids": [id] }))),
            );
            rows.push(row.into_block());
        }
        let starred = blocks::menu_item(
            &mut b.sel,
            "filter/starred",
            "Starred",
            Handler::Filter("filter/starred".to_owned()),
        );
        let funnel = blocks::menu(
            "filter",
            vec![blocks::menu_section("Show", vec![starred])],
            &mut b.sel,
        );
        let lens = blocks::action(
            &mut b.sel,
            "lens/week",
            "Week",
            "",
            Handler::Lens("week".to_owned()),
        );
        let mut blocks_out = vec![
            blocks::section(&mut b.sel, "section/lens", "View")
                .trailing(lens)
                .into_block(),
        ];
        blocks_out.extend(rows);
        let (funnel, filters) = split_filters(funnel, usize::MAX);
        room(wire::RoomKind::AppPlace, "notes")
            .title("Notes")
            .filter(&mut b.sel, funnel, filters, b.ui)
            .search(&mut b.sel, b.ui, "Search notes")
            .ready(blocks_out)
            .secure()
            .build()
    }
}

struct Note(String);

impl RoomScreen for Note {
    fn key(&self) -> String {
        format!("note/{}", self.0)
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        room(wire::RoomKind::PushedPage, &self.key())
            .title(&self.0)
            .back(&mut b.sel, "Notes")
            .ready(vec![blocks::prose("A body")])
            .build()
    }
}

struct ReaderParent;

impl RoomScreen for ReaderParent {
    fn key(&self) -> String {
        "reader-parent".to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let answer = b
            .run(&notes::LIST, &Args::new())
            .expect("the parent notes read succeeds");
        let mut rows = answer
            .rows
            .into_iter()
            .map(|note| {
                blocks::row(
                    &mut b.sel,
                    &format!("row/{}", note.id),
                    &note.title,
                    Handler::Open("note/n3".to_owned()),
                )
                .into_block()
            })
            .collect::<Vec<_>>();
        rows.push(
            blocks::row(
                &mut b.sel,
                "open-child",
                "Open child",
                Handler::Open("note/n3".to_owned()),
            )
            .into_block(),
        );
        room(wire::RoomKind::AppPlace, "reader-parent")
            .title("Reader parent")
            .ready(rows)
            .build()
    }
}

struct Twice;

impl RoomScreen for Twice {
    fn key(&self) -> String {
        "twice".to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let row = blocks::row(&mut b.sel, "row/1", "One", Handler::Back);
        let again = blocks::row(&mut b.sel, "row/1", "Two", Handler::Back);
        room(wire::RoomKind::PushedPage, "twice")
            .ready(vec![row.into_block(), again.into_block()])
            .build()
    }
}

struct Typing;

impl RoomScreen for Typing {
    fn key(&self) -> String {
        "typing".to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let title = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            "title",
            "Title",
            wire::RoomTextKind::Line,
            "",
            5,
        )
        .build();
        let save = form::explicit(
            &mut b.sel,
            form::Explicit {
                save_label: "Save",
                save: Handler::Tag("save".to_owned()),
                cancel_label: "Cancel",
                cancel: Handler::Back,
                save_enabled: true,
                dirty: false,
                drafted: false,
            },
        );
        room(wire::RoomKind::Editor, "typing")
            .ready(vec![form::form(vec![title], vec![], Save::Explicit(save))])
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        Outcome::say(&format!("tag {tag}"))
    }
}

struct Calendar {
    anchor: String,
}

impl RoomScreen for Calendar {
    fn key(&self) -> String {
        "calendar".to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let canvas = blocks::canvas(&mut b.sel, "canvas", "canvas");
        let grid = blocks::calendar_grid(wire::RoomCalendarGrid {
            view: wire::RoomCalendarView::Day as i32,
            anchor_day: self.anchor.clone(),
            create_selector_id: canvas,
            ..wire::RoomCalendarGrid::default()
        });
        room(wire::RoomKind::AppPlace, "calendar")
            .title("Calendar")
            .ready(vec![grid])
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        use wire::room_canvas_event::Kind as C;
        match (tag, input) {
            ("canvas", Input::Canvas(C::CalendarDay(pick))) => {
                self.anchor.clone_from(&pick.day);
                Outcome::default()
            }
            ("canvas", Input::Canvas(C::CalendarCreate(at))) => {
                Outcome::say(&format!("new at {} {}", at.day, at.minute))
            }
            _ => Outcome::refuse("not a canvas event"),
        }
    }
}

fn canvas(selector: &str, kind: wire::room_canvas_event::Kind) -> wire::RoomEvent {
    wire::RoomEvent {
        kind: Some(wire::room_event::Kind::Canvas(wire::RoomCanvasEvent {
            selector_id: selector.to_owned(),
            kind: Some(kind),
        })),
    }
}

fn registry() -> Registry {
    Registry::new()
        .exact("notes", || Box::new(List))
        .exact("twice", || Box::new(Twice))
        .exact("typing", || Box::new(Typing))
        .exact("tagged-action", || Box::new(TaggedAction))
        .exact("read-before-save", || Box::new(ReadBeforeSave))
        .exact("locker", || Box::new(LockerWall))
        .exact("calendar", || {
            Box::new(Calendar {
                anchor: "2026-11-26".to_owned(),
            })
        })
        .with(Box::new(|key| {
            key.strip_prefix("note/")
                .map(|id| Box::new(Note(id.to_owned())) as Box<dyn RoomScreen>)
        }))
}

struct LockerWall;

impl RoomScreen for LockerWall {
    fn key(&self) -> String {
        "locker".to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let unlock = blocks::action(
            &mut b.sel,
            "unlock",
            "Unlock",
            "",
            Handler::Tag("unlock".to_owned()),
        );
        room(wire::RoomKind::SystemPlace, "locker")
            .title("Locker")
            .secure()
            .ready(vec![blocks::wall("Locker", "Open", "", unlock, "Locked")])
            .build()
    }
}

struct ReadBeforeSave;

impl RoomScreen for ReadBeforeSave {
    fn key(&self) -> String {
        "read-before-save".to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let rows = b
            .run(&notes::TRASH, &Args::new())
            .map(|answer| answer.rows)
            .unwrap_or_default();
        let mut room = room(wire::RoomKind::Editor, "read-before-save")
            .title("Edit")
            .key(
                &mut b.sel,
                "save",
                wire::RoomKeyRole::Verb,
                "Check",
                "Save",
                Handler::Tag("save".to_owned()),
            );
        let _ = rows;
        room = room.ready(Vec::new());
        room.build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag == "save" {
            return match e
                .door
                .act(&Act::new("note.edit", json!({ "id": "note-1" })))
            {
                Ok(done) => Outcome::done(&done.sentence, done.undo),
                Err(error) => Outcome::refuse(&error.0),
            };
        }
        Outcome::default()
    }
}

struct TaggedAction;

impl RoomScreen for TaggedAction {
    fn key(&self) -> String {
        "tagged-action".to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        room(wire::RoomKind::Editor, "tagged-action")
            .title("Tagged action")
            .ready(vec![
                blocks::row(
                    &mut b.sel,
                    "run-action",
                    "Run",
                    Handler::Tag("run".to_owned()),
                )
                .into_block(),
            ])
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        if tag != "run" {
            return Outcome::default();
        }
        match e.door.act(&Act::new("note.edit", json!({"id":"note-1"}))) {
            Ok(done) => Outcome::done(&done.sentence, done.undo),
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

#[test]
fn a_read_failure_fails_closed_and_retry_rebuilds_instead_of_saving_empty_data() {
    let door = Recorder::default();
    let mut rooms = Rooms::new(registry());
    let opened = rooms
        .open(&door, "read-before-save", "home", true)
        .expect("room opens");
    let Some(wire::room::State::Failed(failed)) = opened.room.state.as_ref() else {
        panic!("a failed primary read must not become an empty editor")
    };
    assert_eq!(failed.sentence, "Couldn’t load this page.");
    assert!(opened.room.header.as_ref().unwrap().keys.is_empty());
    assert_eq!(door.read_calls.load(Ordering::Relaxed), 1);

    assert!(
        rooms
            .event(&door, opened.instance, &tap("save"))
            .expect("stale Save selector is ignored")
            .is_none()
    );
    assert!(door.acts.lock().unwrap().is_empty());

    let retried = rooms
        .event(&door, opened.instance, &tap(&failed.retry_selector_id))
        .expect("retry rebuilds the room")
        .expect("retry returns a shown room");
    assert!(matches!(
        retried.room.state,
        Some(wire::room::State::Failed(_))
    ));
    assert_eq!(door.read_calls.load(Ordering::Relaxed), 2);
    assert!(door.acts.lock().unwrap().is_empty());
}

#[test]
fn people_groups_separated_names_under_one_rail_entry_per_letter() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = super::room_support::phone(dir.path(), "people-rail");
    for (index, title) in ["123", "Alice", "Bob", "Álvaro", "李"].iter().enumerate() {
        super::room_support::command(
            &handle,
            "person.add",
            json!({ "title": title }),
            &format!("person-{index}"),
        );
    }
    let shown = super::room_support::open(&handle, "people", true);
    let sections: Vec<_> = ready_blocks(shown.room.as_ref().expect("the roster"))
        .iter()
        .filter_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Section(section)) if section.rail => {
                Some((section.heading.as_str(), section.blocks.len()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(sections, [("A", 2), ("B", 1), ("#", 2)]);
}

#[test]
fn people_search_reads_no_roster_until_the_query_is_cleared() {
    use centraid_search::runner::{Batch, Status};

    let door = Recorder::default();
    let mut page = centraid_screens::room::people::registry()
        .make("people")
        .expect("the People page");
    let mut ui = centraid_screens::room::ui::Ui::default();
    ui.set_term("Maya");
    *door.search_reply.lock().unwrap() = Some(Status::Pending);
    let pending = page.build(&mut Build::new(&mut ui, &door, 1));
    assert!(ready_blocks(&pending).is_empty());

    *door.search_reply.lock().unwrap() = Some(Status::Ready(Ok(Batch {
        page: centraid_search::Page {
            rows: Vec::new(),
            next: None,
        },
        corrected: String::new(),
        indexing: false,
        scope: String::new(),
    })));
    let empty = page.build(&mut Build::new(&mut ui, &door, 1));
    assert!(matches!(
        ready_blocks(&empty)[0].kind,
        Some(wire::room_block::Kind::Empty(_))
    ));

    ui.set_term("Ravi");
    *door.search_reply.lock().unwrap() = Some(Status::Ready(Err("unavailable".to_owned())));
    let failed = page.build(&mut Build::new(&mut ui, &door, 1));
    assert!(matches!(failed.state, Some(wire::room::State::Failed(_))));
    assert_eq!(door.read_calls.load(Ordering::Relaxed), 0);

    ui.set_term("  ");
    let roster = page.build(&mut Build::new(&mut ui, &door, 1));
    assert!(matches!(roster.state, Some(wire::room::State::Failed(_))));
    assert!(door.read_calls.load(Ordering::Relaxed) > 0);
}

#[test]
fn locker_search_reads_and_selects_only_matching_items() {
    use centraid_search::runner::{Batch, Status};

    let door = Recorder::default();
    door.locker_open.store(true, Ordering::Relaxed);
    let mut page = centraid_screens::room::locker::registry()
        .make("locker")
        .expect("the Locker page");
    let mut ui = centraid_screens::room::ui::Ui::default();
    ui.set_term("Harbour");
    *door.search_reply.lock().unwrap() = Some(Status::Pending);
    let pending = page.build(&mut Build::new(&mut ui, &door, 1));
    assert!(pending.secure);
    assert_eq!(door.read_calls.load(Ordering::Relaxed), 0);
    assert!(ready_blocks(&pending).is_empty());

    let item = "01900000-0000-7000-8000-000000000123";
    *door.search_reply.lock().unwrap() = Some(Status::Ready(Ok(Batch {
        page: centraid_search::Page {
            rows: vec![centraid_search::Target {
                entity: "locker_item".to_owned(),
                id: item.to_owned(),
                title: "Harbour".to_owned(),
                ..Default::default()
            }],
            next: None,
        },
        corrected: String::new(),
        indexing: false,
        scope: "locker".to_owned(),
    })));
    ui.select_mode(true);
    ui.pick("unrelated");
    let found = page.build(&mut Build::new(&mut ui, &door, 1));
    assert!(found.secure);
    assert_eq!(door.read_calls.load(Ordering::Relaxed), 1);
    assert_eq!(ui.picked_count(), 0);
    assert!(!ui.pick_all());
    assert_eq!(ui.picked().collect::<Vec<_>>(), [item]);

    ui.set_term("  ");
    let list = page.build(&mut Build::new(&mut ui, &door, 1));
    assert!(list.secure);
    assert!(matches!(list.state, Some(wire::room::State::Failed(_))));
    assert_eq!(door.read_calls.load(Ordering::Relaxed), 2);
}

#[test]
fn a_new_search_cannot_select_hits_from_the_previous_query_while_it_waits() {
    use centraid_screens::room::{Ui, docs, notes, people};
    use centraid_search::runner::Status;

    for (app, entity, registry) in [
        ("notes", "note", notes::registry()),
        ("docs", "document", docs::registry()),
        ("people", "person", people::registry()),
    ] {
        let door = Recorder::default();
        *door.search_reply.lock().unwrap() = Some(Status::Pending);
        let mut page = registry.make(app).expect("an app page");
        let mut ui = Ui::default();
        ui.set_term("Harbour");
        ui.begin_search("Harbour");
        ui.append_search_page(
            vec![centraid_search::Target {
                entity: entity.to_owned(),
                id: "first".to_owned(),
                title: "Harbour".to_owned(),
                ..Default::default()
            }],
            None,
        );
        ui.set_term(" Harbour ");
        assert_eq!(ui.search_hits().len(), 1);
        ui.set_term("Lagoon");
        ui.select_mode(true);
        page.build(&mut Build::new(&mut ui, &door, 1));
        assert!(ui.search_pending);
        assert!(ui.search_hits().is_empty(), "{app}");
        assert!(!ui.pick_all());
        assert_eq!(ui.picked_count(), 0, "{app}");
    }
}

#[test]
fn a_search_does_not_load_the_pages_hidden_behind_its_results() {
    use centraid_screens::room::{docs, notes, photos};
    use centraid_search::runner::Status;

    for (key, registry, metadata_reads) in [
        ("photos", photos::registry(), 0),
        ("notes", notes::registry(), 2), // Personal note count and export availability.
        ("docs", docs::registry(), 2),   // Filter labels and library count.
    ] {
        let door = Recorder::default();
        *door.search_reply.lock().unwrap() = Some(Status::Pending);
        let mut page = registry.make(key).expect("an app page");
        let mut ui = centraid_screens::room::ui::Ui::default();
        ui.set_term("Harbour");
        let pending = page.build(&mut Build::new(&mut ui, &door, 1));
        assert!(
            matches!(pending.state, Some(wire::room::State::Ready(_))),
            "{key}"
        );
        // The recorder refuses each read, so the next attempted read opens a new reader.
        assert_eq!(
            door.read_calls.load(Ordering::Relaxed),
            metadata_reads,
            "{key}"
        );

        ui.set_term("");
        let list = page.build(&mut Build::new(&mut ui, &door, 1));
        assert!(
            matches!(list.state, Some(wire::room::State::Failed(_))),
            "{key}"
        );
    }
}

#[test]
fn snapshots_have_increasing_revisions_for_one_room_instance() {
    let door = Recorder::default();
    let mut rooms = Rooms::new(registry());
    let opened = rooms.open(&door, "notes", "home", true).unwrap();
    let search_open = rooms
        .event(&door, opened.instance, &tap("search"))
        .unwrap()
        .unwrap();
    let search_selector = search_open
        .room
        .search
        .as_ref()
        .expect("search open")
        .selector_id
        .clone();
    let changed = rooms
        .event(
            &door,
            opened.instance,
            &type_into(&search_selector, 1, "bread"),
        )
        .unwrap()
        .unwrap();
    assert_eq!(opened.instance, search_open.instance);
    assert_eq!(opened.instance, changed.instance);
    assert!(opened.revision < search_open.revision);
    assert!(search_open.revision < changed.revision);
}

#[test]
fn background_relock_failure_keeps_only_the_locked_wall_and_refusal() {
    let door = Recorder::default();
    let mut rooms = Rooms::new(registry());
    let opened = rooms.open(&door, "locker", "home", true).unwrap();
    let attempted = AtomicBool::new(false);
    let locked = rooms.background_lock_locker(&door, || {
        attempted.store(true, Ordering::Relaxed);
        Err::<(), _>("injected")
    });
    assert!(attempted.load(Ordering::Relaxed));
    assert_eq!(locked.len(), 1);
    let wall = &locked[0].room;
    assert!(wall.secure);
    assert_eq!(wall.key, "locker");
    let Some(wire::room::State::Ready(ready)) = wall.state.as_ref() else {
        panic!("the wall remains ready")
    };
    assert!(matches!(
        ready.blocks[0].kind.as_ref(),
        Some(wire::room_block::Kind::Wall(_))
    ));
    let status = wall.status_line.as_ref().expect("neutral refused status");
    assert!(status.refused);
    assert_eq!(status.sentence, "That didn’t work. Try again.");
    assert!(locked[0].revision > opened.revision);
}

struct Harness {
    rooms: Rooms,
    door: Arc<Recorder>,
}

impl Harness {
    fn open(&mut self, key: &str, tab: &str, root: bool) -> Result<Shown, Refusal> {
        self.rooms.open(&*self.door, key, tab, root)
    }

    fn event(&mut self, instance: u64, event: &wire::RoomEvent) -> Result<Option<Shown>, Refusal> {
        self.rooms.event(&*self.door, instance, event)
    }

    fn changed<const N: usize>(&mut self, tables: [&str; N]) -> Vec<Shown> {
        self.rooms.changed(&*self.door, tables)
    }

    fn depth(&self, tab: &str) -> usize {
        self.rooms.depth(tab)
    }
}

fn rooms() -> (Harness, Arc<Recorder>) {
    let door = Arc::new(Recorder::default());
    (
        Harness {
            rooms: Rooms::new(registry()),
            door: door.clone(),
        },
        door,
    )
}

#[test]
fn a_generic_child_room_inherits_the_rust_assigned_app_hue() {
    let door = Recorder::default();
    let mut rooms = Rooms::new(registry());
    let notes = rooms
        .open(&door, "notes", "home", true)
        .expect("Notes opens");
    assert_eq!(notes.room.hue_key, "notes");

    let child = rooms
        .event(&door, notes.instance, &tap("row/n1"))
        .expect("the row opens")
        .expect("the child is shown");
    assert_eq!(child.room.key, "note/n1");
    assert_eq!(child.room.hue_key, "notes");
}

fn tap(id: &str) -> wire::RoomEvent {
    wire::RoomEvent {
        kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
            selector_id: id.to_owned(),
            ..Default::default()
        })),
    }
}

fn type_into(id: &str, seq: u64, text: &str) -> wire::RoomEvent {
    wire::RoomEvent {
        kind: Some(wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: id.to_owned(),
            seq,
            value: Some(wire::room_change::Value::Text(text.to_owned())),
        })),
    }
}

fn scrolled(anchor: &str, fraction: u32) -> wire::RoomEvent {
    wire::RoomEvent {
        kind: Some(wire::room_event::Kind::Scrolled(wire::RoomScrolled {
            anchor_selector_id: anchor.to_owned(),
            anchor_fraction_milli: fraction,
        })),
    }
}

fn ready_blocks(room: &wire::Room) -> &[wire::RoomBlock] {
    match &room.state {
        Some(wire::room::State::Ready(ready)) => &ready.blocks,
        other => panic!("not ready: {other:?}"),
    }
}

fn titles(room: &wire::Room) -> Vec<String> {
    ready_blocks(room)
        .iter()
        .filter_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Row(row)) => Some(row.title.clone()),
            _ => None,
        })
        .collect()
}

fn text_of(room: &wire::Room) -> (String, u64) {
    let Some(wire::room_block::Kind::Form(form)) = &ready_blocks(room)[0].kind else {
        panic!("a form");
    };
    let Some(wire::room_field::Input::Text(text)) = &form.fields[0].input else {
        panic!("a text field");
    };
    (text.value.clone(), text.rev)
}

#[test]
fn a_selector_claimed_twice_refuses_the_room() {
    let (mut rooms, _) = rooms();
    let refusal = rooms.open("twice", "t", true).unwrap_err();
    assert_eq!(refusal, Refusal::Room(RoomError::Repeated("row/1".into())));
    assert_eq!(rooms.depth("t"), 0);
}

#[test]
fn an_unknown_key_and_an_unknown_instance_are_refused() {
    let (mut rooms, _) = rooms();
    assert!(matches!(
        rooms.open("nowhere", "t", true),
        Err(Refusal::NoRoom(_))
    ));
    assert!(matches!(
        rooms.event(9, &tap("x")),
        Err(Refusal::NoInstance(9))
    ));
}

#[test]
fn a_swipe_runs_the_catalogue_action_and_the_status_line_offers_undo() {
    let (mut rooms, door) = rooms();
    let first = rooms.open("notes", "t", true).unwrap();
    let shown = rooms
        .event(first.instance, &tap("row/n1/trash"))
        .unwrap()
        .unwrap();
    assert_eq!(door.acts.lock().unwrap().as_slice(), ["entity.trash"]);
    let line = shown.room.status_line.expect("a status line");
    assert_eq!(line.sentence, "Note moved to trash");
    assert!(!line.action_selector_id.is_empty());
    let after = rooms
        .event(shown.instance, &tap(&line.action_selector_id))
        .unwrap()
        .unwrap();
    assert_eq!(*door.undone.lock().unwrap(), 1);
    assert_eq!(
        after.room.status_line.unwrap().sentence,
        "Back where it was"
    );
}

#[test]
fn a_new_room_action_cannot_be_undone_from_an_older_status_line() {
    let (mut rooms, door) = rooms();
    let first = rooms.open("notes", "first", true).unwrap();
    let first = rooms
        .event(first.instance, &tap("row/n1/trash"))
        .unwrap()
        .unwrap();
    let old_undo = first.room.status_line.unwrap().action_selector_id;

    let second = rooms.open("notes", "second", true).unwrap();
    let second = rooms
        .event(second.instance, &tap("row/n2/trash"))
        .unwrap()
        .unwrap();
    assert!(
        !second
            .room
            .status_line
            .unwrap()
            .action_selector_id
            .is_empty()
    );

    let stale = rooms
        .event(first.instance, &tap(&old_undo))
        .unwrap()
        .unwrap();
    assert!(
        stale
            .room
            .status_line
            .unwrap()
            .action_selector_id
            .is_empty()
    );
    assert!(
        rooms
            .event(first.instance, &tap(&old_undo))
            .unwrap()
            .is_none(),
        "a stale second tap remains inert after the refused status rebuild"
    );
    assert_eq!(*door.undone.lock().unwrap(), 0);
    assert_eq!(
        door.acts.lock().unwrap().as_slice(),
        ["entity.trash", "entity.trash"],
        "stale Undo taps do not run the later room's inverse"
    );
}

#[test]
fn a_tag_action_in_another_room_invalidates_the_older_undo() {
    let (mut rooms, door) = rooms();
    let first = rooms.open("notes", "first", true).unwrap();
    let first = rooms
        .event(first.instance, &tap("row/n1/trash"))
        .unwrap()
        .unwrap();
    let old_undo = first.room.status_line.unwrap().action_selector_id;

    let second = rooms.open("tagged-action", "second", true).unwrap();
    let second = rooms
        .event(second.instance, &tap("run-action"))
        .unwrap()
        .unwrap();
    assert_eq!(
        second.room.status_line.unwrap().sentence,
        "Note moved to trash"
    );

    let stale = rooms
        .event(first.instance, &tap(&old_undo))
        .unwrap()
        .expect("first stale tap shows the refusal");
    let line = stale.room.status_line.unwrap();
    assert!(line.refused);
    assert!(line.action_selector_id.is_empty());
    assert!(
        rooms
            .event(first.instance, &tap(&old_undo))
            .unwrap()
            .is_none()
    );
    assert_eq!(*door.undone.lock().unwrap(), 0);
}

#[test]
fn a_refused_action_does_not_invalidate_an_older_undo() {
    let (mut rooms, door) = rooms();
    let first = rooms.open("notes", "first", true).unwrap();
    let first = rooms
        .event(first.instance, &tap("row/n1/trash"))
        .unwrap()
        .unwrap();
    let undo = first.room.status_line.unwrap().action_selector_id;

    let second = rooms.open("notes", "second", true).unwrap();
    *door.refuse.lock().unwrap() = true;
    let refused = rooms
        .event(second.instance, &tap("row/n2/trash"))
        .unwrap()
        .unwrap();
    assert!(refused.room.status_line.unwrap().refused);

    *door.refuse.lock().unwrap() = false;
    let undone = rooms.event(first.instance, &tap(&undo)).unwrap().unwrap();
    assert_eq!(
        undone.room.status_line.unwrap().sentence,
        "Back where it was"
    );
    assert_eq!(*door.undone.lock().unwrap(), 1);
}

#[test]
fn a_refusal_never_carries_the_undo_of_an_earlier_action() {
    let (mut rooms, door) = rooms();
    let first = rooms.open("notes", "t", true).unwrap();
    let first = rooms
        .event(first.instance, &tap("row/n1/trash"))
        .unwrap()
        .unwrap();
    assert!(
        !first
            .room
            .status_line
            .unwrap()
            .action_selector_id
            .is_empty()
    );

    *door.refuse.lock().unwrap() = true;
    let refused = rooms
        .event(first.instance, &tap("row/n2/trash"))
        .unwrap()
        .unwrap();
    let line = refused.room.status_line.unwrap();
    assert!(line.refused);
    assert_eq!(line.action_selector_id, "", "{}", line.sentence);
}

#[test]
fn a_noop_action_does_not_invalidate_an_older_undo() {
    let (mut rooms, door) = rooms();
    let first = rooms.open("notes", "first", true).unwrap();
    let first = rooms
        .event(first.instance, &tap("row/n1/trash"))
        .unwrap()
        .unwrap();
    let undo = first.room.status_line.unwrap().action_selector_id;

    let second = rooms.open("notes", "second", true).unwrap();
    *door.no_op.lock().unwrap() = true;
    let no_op = rooms
        .event(second.instance, &tap("row/n2/trash"))
        .unwrap()
        .unwrap();
    assert!(
        no_op
            .room
            .status_line
            .unwrap()
            .action_selector_id
            .is_empty()
    );

    let undone = rooms.event(first.instance, &tap(&undo)).unwrap().unwrap();
    assert_eq!(
        undone.room.status_line.unwrap().sentence,
        "Back where it was"
    );
    assert_eq!(*door.undone.lock().unwrap(), 1);
}

#[test]
fn a_failed_undo_keeps_its_retry_status() {
    let (mut rooms, door) = rooms();
    let first = rooms.open("notes", "first", true).unwrap();
    let first = rooms
        .event(first.instance, &tap("row/n1/trash"))
        .unwrap()
        .unwrap();
    let undo = first.room.status_line.unwrap().action_selector_id;

    *door.refuse_undo.lock().unwrap() = true;
    let failed = rooms.event(first.instance, &tap(&undo)).unwrap().unwrap();
    let line = failed.room.status_line.unwrap();
    assert!(line.refused);
    assert!(!line.action_selector_id.is_empty());

    *door.refuse_undo.lock().unwrap() = false;
    let retried = rooms
        .event(failed.instance, &tap(&line.action_selector_id))
        .unwrap()
        .unwrap();
    assert_eq!(
        retried.room.status_line.unwrap().sentence,
        "Back where it was"
    );
    assert_eq!(*door.undone.lock().unwrap(), 1);
}

#[test]
fn a_refused_action_shows_the_cores_sentence_and_nothing_else() {
    let (mut rooms, door) = rooms();
    *door.refuse.lock().unwrap() = true;
    let first = rooms.open("notes", "t", true).unwrap();
    let shown = rooms
        .event(first.instance, &tap("row/n1/trash"))
        .unwrap()
        .unwrap();
    let line = shown.room.status_line.unwrap();
    assert!(line.refused && line.action_selector_id.is_empty());
    assert_eq!(line.sentence, "That note changed. Reload.");
}

#[test]
fn the_text_field_takes_a_rising_seq_and_answers_with_value_and_rev() {
    let (mut rooms, _) = rooms();
    let first = rooms.open("typing", "t", true).unwrap();
    assert_eq!(text_of(&first.room), (String::new(), 0));
    let one = rooms
        .event(first.instance, &type_into("field/title", 1, "Br"))
        .unwrap()
        .unwrap();
    assert_eq!(text_of(&one.room), ("Br".to_owned(), 1));
    let stale = rooms
        .event(first.instance, &type_into("field/title", 1, "Nope"))
        .unwrap();
    assert!(stale.is_none(), "a repeated seq changes nothing");
    let cut = rooms
        .event(first.instance, &type_into("field/title", 4, "Bread!!"))
        .unwrap()
        .unwrap();
    assert_eq!(
        text_of(&cut.room),
        ("Bread".to_owned(), 2),
        "Rust keeps its own value and the shell adopts it"
    );
}

#[test]
fn a_tag_event_reaches_the_screen_and_its_words_land_on_the_status_line() {
    let (mut rooms, _) = rooms();
    let first = rooms.open("typing", "t", true).unwrap();
    let shown = rooms
        .event(first.instance, &tap("form/save"))
        .unwrap()
        .unwrap();
    assert_eq!(shown.room.status_line.unwrap().sentence, "tag save");
}

#[test]
fn keep_my_place_saves_on_push_and_restores_once_on_pop() {
    let (mut rooms, _) = rooms();
    let first = rooms.open("notes", "t", true).unwrap();
    let id = first.instance;
    assert!(rooms.event(id, &scrolled("row/n2", 420)).unwrap().is_none());
    let search_open = first
        .room
        .search
        .as_ref()
        .expect("search control exists")
        .selector_id
        .clone();
    let opened_search = rooms
        .event(id, &tap(&search_open))
        .unwrap()
        .expect("search opens");
    let search_input = opened_search
        .room
        .search
        .as_ref()
        .expect("search input exists")
        .selector_id
        .clone();
    let typed = rooms
        .event(id, &type_into(&search_input, 1, "bread"))
        .unwrap()
        .unwrap();
    assert_eq!(titles(&typed.room), ["Bread", "Banana bread"]);
    rooms.event(id, &tap("filter/starred")).unwrap();
    rooms.event(id, &tap("lens/week")).unwrap();
    let pushed = rooms.event(id, &tap("row/n1")).unwrap().unwrap();
    assert_eq!(pushed.depth, 2);
    assert_eq!(pushed.movement, centraid_screens::room::Move::Push);
    assert!(pushed.room.restore.is_none());

    let popped = rooms.event(pushed.instance, &tap("back")).unwrap().unwrap();
    assert_eq!(popped.movement, centraid_screens::room::Move::Pop);
    assert_eq!(popped.depth, 1);
    let place = popped
        .room
        .restore
        .clone()
        .expect("restore on the first ready after a pop");
    assert_eq!(place.anchor_selector_id, "row/n2");
    assert_eq!(place.anchor_fraction_milli, 420);
    assert_eq!(place.search_term, "bread");
    assert_eq!(place.filter_selector_ids, ["filter/starred"]);
    assert_eq!(
        titles(&popped.room),
        ["Bread"],
        "the answer is the same filtered, searched list"
    );

    let reloaded = rooms.changed(["entity"]);
    assert_eq!(reloaded.len(), 1);
    assert!(
        reloaded[0].room.restore.is_none(),
        "a reload never re-sends restore"
    );
}

#[test]
fn a_commit_reloads_only_the_rooms_whose_reads_it_reaches() {
    let (mut rooms, _) = rooms();
    let first = rooms.open("notes", "t", true).unwrap();
    assert!(rooms.changed(["person", "event"]).is_empty());
    let reloaded = rooms.changed(["event", "entity"]);
    assert_eq!(reloaded.len(), 1);
    assert_eq!(reloaded[0].instance, first.instance);
    assert_eq!(reloaded[0].movement, centraid_screens::room::Move::Reload);
}

#[test]
fn a_covered_room_is_not_reloaded_but_is_built_again_when_uncovered() {
    let database = tempfile::tempdir().expect("reader database directory");
    let vault_path = database.path().join("vault.db");
    let vault = centraid_vault::Vault::create(&vault_path).expect("test vault is founded");
    vault.found("Household", "Ada").expect("vault owner");
    let commands = centraid_vault::commands::Registry::with_system_commands().expect("commands");
    let owner = centraid_vault::Principal::owner("covered-room-test");
    vault
        .execute(
            &commands,
            &owner,
            &centraid_vault::commands::Command::new(
                "note.create",
                json!({"title":"First note", "body":"Seed"}),
            ),
        )
        .expect("first note is written");
    drop(vault);
    let door = Recorder::default();
    *door.reader_path.lock().unwrap() = Some(vault_path.clone());
    let registry = Registry::new()
        .exact("reader-parent", || Box::new(ReaderParent))
        .with(Box::new(|key| {
            key.strip_prefix("note/")
                .map(|id| Box::new(Note(id.to_owned())) as Box<dyn RoomScreen>)
        }));
    let mut rooms = Rooms::new(registry);
    let first = rooms.open(&door, "reader-parent", "t", true).unwrap();
    let reads_after_first_build = door.read_calls.load(Ordering::Relaxed);
    assert_eq!(reads_after_first_build, 1);
    let child = rooms
        .event(&door, first.instance, &tap("open-child"))
        .unwrap()
        .unwrap();
    let vault = centraid_vault::Vault::open(&vault_path).expect("test vault reopens");
    vault
        .execute(
            &commands,
            &owner,
            &centraid_vault::commands::Command::new(
                "note.create",
                json!({"title":"Added while covered", "body":"Fresh"}),
            ),
        )
        .expect("second note is written while the parent is covered");
    drop(vault);
    assert!(
        rooms.changed(&door, ["entity"]).is_empty(),
        "the child reads nothing"
    );
    assert_eq!(
        door.read_calls.load(Ordering::Relaxed),
        reads_after_first_build,
        "a covered parent does not run its build reads"
    );
    let back = rooms
        .event(&door, child.instance, &tap("back"))
        .unwrap()
        .unwrap();
    assert_eq!(back.instance, first.instance);
    assert!(
        door.read_calls.load(Ordering::Relaxed) > reads_after_first_build,
        "uncovering rebuilds the parent and runs its declared read"
    );
    let rendered = snapshot::render(&back.room);
    assert!(
        rendered.contains("First note") && rendered.contains("Added while covered"),
        "the uncovered parent reflects rows added while covered: {rendered}"
    );
}

#[test]
fn a_tap_on_a_stale_selector_changes_nothing() {
    let (mut rooms, _) = rooms();
    let first = rooms.open("notes", "t", true).unwrap();
    assert!(
        rooms
            .event(first.instance, &tap("row/gone"))
            .unwrap()
            .is_none()
    );
}

#[test]
fn a_new_root_replaces_the_stack() {
    let (mut rooms, _) = rooms();
    let first = rooms.open("notes", "t", true).unwrap();
    rooms.event(first.instance, &tap("row/n1")).unwrap();
    assert_eq!(rooms.depth("t"), 2);
    let again = rooms.open("notes", "t", true).unwrap();
    assert_eq!(again.depth, 1);
    assert_eq!(again.movement, centraid_screens::room::Move::Replace);
}

#[test]
fn the_list_room_reads_as_text() {
    let (mut rooms, _) = rooms();
    let first = rooms.open("notes", "t", true).unwrap();
    snapshot::assert_room("harness_notes_list", &first.room);
}

#[test]
fn a_canvas_event_is_routed_to_its_screen_with_its_typed_payload() {
    let (mut rooms, _) = rooms();
    let first = rooms.open("calendar", "t", true).unwrap();
    let picked = rooms
        .event(
            first.instance,
            &canvas(
                "canvas",
                wire::room_canvas_event::Kind::CalendarDay(wire::RoomCalendarPickDay {
                    day: "2026-12-01".into(),
                }),
            ),
        )
        .unwrap()
        .unwrap();
    let Some(wire::room::State::Ready(ready)) = &picked.room.state else {
        panic!("ready");
    };
    let Some(wire::room_block::Kind::CalendarGrid(grid)) = &ready.blocks[0].kind else {
        panic!("a calendar grid");
    };
    assert_eq!(grid.anchor_day, "2026-12-01");

    let created = rooms
        .event(
            first.instance,
            &canvas(
                "canvas",
                wire::room_canvas_event::Kind::CalendarCreate(wire::RoomCalendarCreateAt {
                    day: "2026-12-02".into(),
                    minute: 540,
                    all_day: false,
                }),
            ),
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        created.room.status_line.unwrap().sentence,
        "new at 2026-12-02 540"
    );

    let stale = rooms
        .event(
            first.instance,
            &canvas(
                "not-a-canvas",
                wire::room_canvas_event::Kind::ChartScrub(wire::RoomChartScrubbed {
                    point_id: "p".into(),
                }),
            ),
        )
        .unwrap();
    assert!(
        stale.is_none(),
        "a selector the room does not hold changes nothing"
    );
}

#[test]
fn a_status_line_is_dismissed_once_the_member_navigates_away() {
    let (mut rooms, _) = rooms();
    let list = rooms.open("notes", "t", true).unwrap();
    let trashed = rooms
        .event(list.instance, &tap("row/n1/trash"))
        .unwrap()
        .unwrap();
    assert!(trashed.room.status_line.is_some());
    let child = rooms
        .event(trashed.instance, &tap("row/n2"))
        .unwrap()
        .unwrap();
    assert!(child.room.status_line.is_none());
    let back = rooms.event(child.instance, &tap("back")).unwrap().unwrap();
    assert_eq!(back.room.key, "notes");
    assert!(
        back.room.status_line.is_none(),
        "the line lingered after navigation: {:?}",
        back.room.status_line
    );
}

fn drawn_room(door: &Recorder, registry: Registry, key: &str) -> String {
    let shown = Rooms::new(registry)
        .open(door, key, "home", true)
        .expect("the room opens");
    snapshot::render(&shown.room)
}

#[test]
fn a_reminder_with_an_alert_says_notifications_are_off() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = super::room_support::phone(dir.path(), "alert-off");
    let task = super::room_support::command(
        &handle,
        "task.add",
        json!({ "title": "Pay rent", "due": "2026-12-01T09:00", "reminders": [0] }),
        "add",
    )["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let door = Recorder::default();
    *door.reader_path.lock().unwrap() = Some(
        handle
            .with_vault(|vault| Ok(vault.path().to_owned()))
            .expect("the path"),
    );
    door.alerts.lock().unwrap().permission = Some(wire::NotificationPermission::Denied);
    let form = drawn_room(
        &door,
        centraid_screens::room::shell::registry(),
        &format!("reminders/task/{task}/edit"),
    );
    assert!(form.contains("Notifications are off"), "{form}");
    for page in ["settings", "settings/details"] {
        let page = drawn_room(&door, centraid_screens::room::shell::registry(), page);
        assert!(page.contains("Notifications are off"), "{page}");
        assert!(page.contains("#alerts/settings"), "{page}");
    }
}

#[test]
fn alert_settings_opens_the_remedy_for_the_displayed_warning() {
    use wire::NotificationPermission::{Denied, Granted, NotAsked};

    let dir = tempfile::tempdir().expect("tempdir");
    let handle = super::room_support::phone(dir.path(), "alert-settings");
    let task = super::room_support::command(
        &handle,
        "task.add",
        json!({ "title": "Rent", "due": "2099-01-05T09:00", "reminders": [0] }),
        "task",
    );
    let event = super::room_support::command(
        &handle,
        "event.propose",
        json!({ "title": "Dinner", "timing": "floating", "reminders": [10],
                "starts": "2099-01-05T18:00", "ends": "2099-01-05T19:00" }),
        "event",
    );
    let task = task["id"].as_str().expect("task id");
    let event = event["id"].as_str().expect("event id");
    let door = Recorder::default();
    *door.reader_path.lock().unwrap() = Some(
        handle
            .with_vault(|vault| Ok(vault.path().to_owned()))
            .expect("the path"),
    );
    for key in [
        format!("reminders/task/{task}"),
        format!("reminders/task/{task}/edit"),
        format!("calendar/event/{event}"),
        format!("calendar/event/{event}/edit"),
        "settings".to_owned(),
        "settings/details".to_owned(),
    ] {
        for (permission, channel_off, exact_denied, target) in [
            (Granted, false, true, Some("exact_alarms")),
            (Granted, true, true, Some("notifications")),
            (Denied, false, true, Some("notifications")),
            (Denied, false, false, Some("notifications")),
            (Granted, false, false, None),
            (NotAsked, false, true, None),
        ] {
            *door.alerts.lock().unwrap() = centraid_screens::kit::permission::AlertFacts {
                permission: Some(permission),
                channel_off,
                exact_denied,
                ..Default::default()
            };
            let mut rooms = Rooms::new(centraid_screens::room::shell::registry());
            let shown = rooms.open(&door, &key, "home", true).expect("opens");
            assert_eq!(
                snapshot::render(&shown.room).contains("Allow exact timing"),
                target == Some("exact_alarms"),
                "{key}"
            );
            assert!(rooms.take_effects().is_empty(), "{key}");
            rooms
                .event(&door, shown.instance, &tap("alerts/settings"))
                .expect("tap");
            let effects = rooms.take_effects();
            let actual = match effects.as_slice() {
                [] => None,
                [
                    wire::ShellEffect {
                        kind: Some(wire::shell_effect::Kind::OpenSettings(open)),
                        ..
                    },
                ] => Some(open.system.as_str()),
                _ => panic!("{key}: expected a single settings effect, got {effects:?}"),
            };
            assert_eq!(
                actual, target,
                "{key} {permission:?} {channel_off} {exact_denied}"
            );
        }
    }
}

#[test]
fn an_items_page_says_notifications_are_off_only_when_an_alert_is_still_to_come() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = super::room_support::phone(dir.path(), "alerts-off");
    let made = |name: &str, input: serde_json::Value| {
        super::room_support::command(&handle, name, input.clone(), &input.to_string())["id"]
            .as_str()
            .expect("an id")
            .to_owned()
    };
    let alerted = made(
        "task.add",
        json!({ "title": "Rent", "due": "2099-01-05T09:00", "reminders": [0] }),
    );
    let plain = made("task.add", json!({ "title": "Milk" }));
    let event = |day: &str| {
        made(
            "event.propose",
            json!({ "title": "Dinner", "timing": "floating", "reminders": [10],
                    "starts": format!("{day}T18:00"), "ends": format!("{day}T19:00") }),
        )
    };
    let (ahead, past) = (event("2099-01-05"), event("1969-01-05"));
    let door = Recorder::default();
    *door.reader_path.lock().unwrap() = Some(
        handle
            .with_vault(|vault| Ok(vault.path().to_owned()))
            .expect("the path"),
    );
    door.alerts.lock().unwrap().permission = Some(wire::NotificationPermission::Denied);
    for (key, says) in [
        (format!("reminders/task/{alerted}"), true),
        (format!("reminders/task/{plain}"), false),
        (format!("calendar/event/{ahead}"), true),
        (format!("calendar/event/{past}"), false),
    ] {
        let page = drawn_room(&door, centraid_screens::room::shell::registry(), &key);
        assert_eq!(
            page.contains("Notifications are off"),
            says,
            "{key}: {page}"
        );
        assert_eq!(page.contains("#alerts/settings"), says, "{key}: {page}");
    }
}

#[test]
fn settings_asks_for_a_saved_copy_until_the_member_has_one_wherever_the_key_syncs() {
    use centraid_screens::custody::secrets::VaultSecrets;

    let asked = |synced: bool, saved: bool| {
        let secrets = VaultSecrets::new();
        let mut ops = VaultSecrets::remember_seed(&"a".repeat(128), synced).first();
        if saved {
            ops.push(VaultSecrets::mark_words_saved());
        }
        let answers = vec![
            wire::SecretAnswer {
                ok: true,
                ..Default::default()
            };
            ops.len()
        ];
        secrets.absorb(&ops, &answers);
        drawn_room(
            &Recorder::default(),
            centraid_screens::room::shell::registry_with(&secrets),
            "settings",
        )
        .contains("Save a copy of your recovery key")
    };
    for synced in [true, false] {
        assert!(asked(synced, false), "a synced key is not a saved copy");
        assert!(!asked(synced, true));
    }
}

#[test]
fn a_page_that_cannot_be_read_names_it_and_keeps_its_title_bar_search_and_more() {
    let door = Recorder::default();
    for (key, registry, title, sentence) in [
        (
            "notes",
            centraid_screens::room::notes::registry(),
            "Notes",
            "Couldn’t load your notes.",
        ),
        (
            "reminders",
            centraid_screens::room::reminders::registry(),
            "Reminders",
            "Couldn’t load your reminders.",
        ),
        (
            "money",
            centraid_screens::room::money::registry(),
            "Money",
            "Couldn’t load your transactions.",
        ),
        (
            "docs",
            centraid_screens::room::docs::registry(),
            "Docs",
            "Couldn’t load your documents.",
        ),
    ] {
        let mut rooms = Rooms::new(registry);
        let opened = rooms
            .open(&door, key, "home", true)
            .expect("the page opens");
        let Some(wire::room::State::Failed(failed)) = opened.room.state.as_ref() else {
            panic!("{key} drew something it could not read")
        };
        assert_eq!(failed.sentence, sentence);
        assert_eq!(failed.retry_label, "Try again");
        assert_eq!(opened.room.header.as_ref().expect("a header").title, title);
        let band = opened.room.band.as_ref().expect("the bar");
        assert!(!band.tabs.is_empty(), "{key}");
        assert!(!band.search_selector_id.is_empty(), "{key}");
        let more = band.more.as_ref().expect("More");
        assert!(
            more.sections
                .iter()
                .any(|section| !section.items.is_empty())
        );
        let search = opened.room.search.as_ref().expect("the search field");
        let typed = rooms
            .event(&door, opened.instance, &tap(&search.selector_id))
            .expect("search opens")
            .expect("and is shown");
        assert!(typed.room.search.as_ref().is_some_and(|search| search.open));
    }
}

#[test]
fn a_home_that_cannot_be_read_keeps_settings_and_the_mark() {
    let door = Recorder::default();
    let mut rooms = Rooms::new(centraid_screens::room::home::registry());
    let opened = rooms.open(&door, "home", "home", true).expect("Home opens");
    assert!(matches!(
        opened.room.state,
        Some(wire::room::State::Failed(_))
    ));
    let header = opened.room.header.as_ref().expect("a header");
    let settings: Vec<&str> = header
        .keys
        .iter()
        .map(|key| key.selector_id.as_str())
        .collect();
    assert_eq!(settings, ["tile/settings"]);
    let lockup = header.lockup.as_ref().expect("the mark");
    assert_eq!(lockup.courtyard_selector_id, "home/courtyard");
}
