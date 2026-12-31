//! Every room walked through the real core in three states: filled, empty and refused.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use centraid_api_proto::core_v1 as wire;
use centraid_core::error::{CoreError, Result};
use centraid_core::rooms::{LockerCode, LockerEarlierPreview, RoomCtx, RoomHost};
use centraid_core::{Core, CoreConfig, Handle};
use centraid_screens::room::RoomRuntime;
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::{Value, json};
use wire::room_event::Kind as E;

use super::room_support::{NOW, WORDS};

const ROOTS: &[&str] = &[
    "home",
    "settings",
    "chat",
    "chat/threads",
    "calendar",
    "docs",
    "health",
    "locker",
    "money",
    "notes",
    "people",
    "photos",
    "reminders",
];
const APPS_WITH_TRASH: &[&str] = &[
    "calendar",
    "docs",
    "health",
    "locker",
    "money",
    "notes",
    "people",
    "photos",
    "reminders",
];
const PAGES_PER_APP: usize = 300;
const TAPS_DEEP: usize = 2;
const PER_SHAPE: usize = 1;
#[derive(Default)]
struct Faults {
    read: AtomicBool,
    save: AtomicBool,
}

impl Faults {
    fn gate(flag: &AtomicBool) -> Result<()> {
        if flag.load(Ordering::SeqCst) {
            return Err(CoreError::Unavailable {
                reason: "refused by the test".to_owned(),
            });
        }
        Ok(())
    }
    fn read(&self) -> Result<()> {
        Self::gate(&self.read)
    }
    fn save(&self) -> Result<()> {
        Self::gate(&self.save)
    }
}

struct Flaky {
    inner: RoomRuntime,
    faults: Arc<Faults>,
}

struct Ctx<'a>(&'a dyn RoomCtx, &'a Faults);

impl RoomHost for Flaky {
    fn call(&self, ctx: &dyn RoomCtx, request: &wire::RoomRequest) -> Result<wire::RoomResponse> {
        self.inner.call(&Ctx(ctx, &self.faults), request)
    }
    fn changed(&self, ctx: &dyn RoomCtx, tables: &[String]) {
        self.inner.changed(&Ctx(ctx, &self.faults), tables);
    }
    fn fill(
        &self,
        ctx: &dyn RoomCtx,
        request: &wire::LockerFillRequest,
    ) -> Result<wire::LockerFillResponse> {
        self.inner.fill(&Ctx(ctx, &self.faults), request)
    }
}

macro_rules! through {
    ($($gate:ident fn $name:ident(&self $(, $arg:ident: $ty:ty)*) $(-> $out:ty)?;)*) => {
        $(fn $name(&self $(, $arg: $ty)*) $(-> $out)? {
            through!(@$gate self);
            self.0.$name($($arg),*)
        })*
    };
    (@free $s:ident) => {};
    (@read $s:ident) => { $s.1.read()?; };
    (@save $s:ident) => { $s.1.save()?; };
}

impl RoomCtx for Ctx<'_> {
    through! {
        free fn now_ms(&self) -> i64;
        free fn hour_cycle_12(&self) -> bool;
        free fn notify_facts(&self) -> Option<wire::NotificationsScheduled>;
        free fn notify_ask_permission(&self);
        save fn command(&self, name: &str, input: &Value, key: &str) -> Result<centraid_vault::commands::CommandOutcome>;
        save fn autosave_command(&self, name: &str, input: &Value, key: &str) -> Result<centraid_vault::commands::CommandOutcome>;
        save fn stage_room_file(&self, bytes: &[u8]) -> Result<String>;
        save fn stage_room_archive(&self) -> Result<String>;
        read fn held_bytes(&self, hash: &str, max_bytes: u64) -> Result<Vec<u8>>;
        free fn remove_room_file(&self, path: &str);
        read fn call(&self, request: &wire::Request) -> Result<wire::Response>;
        free fn device(&self) -> Result<Arc<centraid_core::device::Checked<centraid_core::device::DirStore>>>;
        save fn device_core_write(&self, key: &str, value: Option<&str>) -> Result<()>;
        free fn reminders_source(&self) -> bool;
        free fn vault_id(&self) -> String;
        free fn founded(&self) -> bool;
        free fn opening(&self) -> bool;
        read fn reader(&self) -> Result<centraid_domain::read::Reader>;
        read fn alerting(&self, ids: &[String]) -> Result<Vec<String>>;
        read fn place_turn(&self, task_id: &str) -> Result<centraid_vault::alerts::places::Turn>;
        free fn locker_unlocked(&self) -> bool;
        free fn locker_fill(&self) -> Option<centraid_core::locker_fill::Desk>;
        read fn locker_shared_password_items(&self) -> Result<Vec<String>>;
        free fn locker_epoch(&self) -> u64;
        free fn locker_activity(&self);
        free fn locker_locks_in_ms(&self) -> u64;
        free fn locker_cancel_check(&self);
        free fn locker_unlock(&self) -> Result<(u32, Option<String>)>;
        free fn locker_unlock_failed(&self) -> Result<u32>;
        free fn locker_failed_unlocks(&self) -> Result<(u32, Option<String>)>;
        free fn locker_lock(&self) -> Result<()>;
        read fn locker_import_read(&self, path: &std::path::Path, name: &str) -> Result<()>;
        free fn locker_import_preview(&self) -> Option<Arc<centraid_core::locker_import::ImportPreview>>;
        save fn locker_import_sealed(&self) -> Result<Value>;
        free fn locker_import_forget(&self);
        save fn locker_file_sealed(&self, item: &str, path: &std::path::Path, name: &str, media_type: &str) -> Result<Value>;
        read fn locker_file_note(&self, item: &str, field: &str) -> Result<centraid_core::locker_files::FileNote>;
        save fn locker_file_renamed(&self, item: &str, field: &str, name: &str) -> Result<Value>;
        read fn locker_file_opened(&self, item: &str, field: &str) -> Result<centraid_core::locker_files::OpenedFile>;
        read fn locker_reveal_field(&self, item: &str, field: &str) -> Result<zeroize::Zeroizing<String>>;
        read fn locker_otp_code(&self, item: &str, field: &str) -> Result<LockerCode>;
        read fn locker_reveal_earlier_field(&self, item: &str, seq: i64, field: &str) -> Result<zeroize::Zeroizing<String>>;
        read fn live_state(&self, id: &str) -> Result<Value>;
        read fn locker_earlier_preview(&self, item: &str, seq: i64, against: Option<i64>) -> Result<LockerEarlierPreview>;
        save fn locker_seal_field(&self, field: &str, plaintext: &str) -> Result<(String, String)>;
        read fn search(&self, request: &centraid_search::EachRequest) -> Result<Vec<centraid_search::Target>>;
        free fn search_invalidate(&self);
        free fn search_cancel(&self, channel: u64);
        free fn search_ready(&self, channel: u64) -> bool;
        free fn search_ready_channel(&self) -> Option<u64>;
        free fn search_latest(&self, job: &centraid_search::runner::Job) -> Option<centraid_search::runner::Status>;
        read fn search_page(&self, request: &centraid_search::SearchRequest) -> Result<centraid_search::Answer>;
        read fn search_correction(&self, kinds: &[String], query: &str, thin: bool) -> Result<Option<String>>;
        free fn push(&self, shown: wire::RoomShown);
        free fn push_effect(&self, effect: wire::ShellEffect);
    }
}

struct Node {
    name: String,
    parent: Option<usize>,
    text: Vec<(String, String)>,
    off: bool,
    chosen: bool,
}

/// The messages of a room, read from its `Debug` form: prost offers no reflection.
fn nodes(room: &wire::Room) -> Vec<Node> {
    let debug = format!("{room:?}");
    let mut out: Vec<Node> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let mut word = String::new();
    let mut field = String::new();
    let mut chars = debug.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                let mut value = String::new();
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => value.extend(chars.next()),
                        c => value.push(c),
                    }
                }
                if let Some(&at) = open.last() {
                    out[at].text.push((field.clone(), value));
                }
                word.clear();
            }
            '{' => {
                out.push(Node {
                    name: std::mem::take(&mut word),
                    parent: open.last().copied(),
                    text: Vec::new(),
                    off: false,
                    chosen: false,
                });
                open.push(out.len() - 1);
            }
            '}' => {
                mark(&mut out, &open, &word, &field);
                word.clear();
                open.pop();
            }
            ':' => field = std::mem::take(&mut word),
            c if c.is_alphanumeric() || c == '_' => word.push(c),
            ' ' => {}
            _ => {
                mark(&mut out, &open, &word, &field);
                word.clear();
            }
        }
    }
    out
}

/// A disabled, informational or shell-opened control has nothing to answer a tap with.
fn mark(out: &mut [Node], open: &[usize], word: &str, field: &str) {
    let inert = matches!((field, word), ("enabled", "false"))
        || matches!((field, word), ("informational" | "opens_filters", "true"));
    if matches!((field, word), ("selected" | "checked", "true"))
        && let Some(&at) = open.last()
    {
        out[at].chosen = true;
    }
    if inert && let Some(&at) = open.last() {
        out[at].off = true;
    }
}

fn get<'a>(node: &'a Node, field: &str) -> &'a str {
    node.text
        .iter()
        .find(|(name, _)| name == field)
        .map_or("", |(_, value)| value)
}

#[derive(Clone, Debug, PartialEq)]
enum Control {
    Tap,
    HoldPhoto(String),
    PickDay(String),
    Format(String, wire::RoomNoteFormatted),
    Text,
    Option(String),
    Flag,
}

impl Control {
    /// The same for one control on two visits to its page.
    fn name(&self) -> String {
        match self {
            Self::Format(..) => "Format".to_owned(),
            other => format!("{other:?}"),
        }
    }
}

const CONTAINERS: &[&str] = &[
    "RoomMenu",
    "RoomSection",
    "RoomFieldGroup",
    "RoomRepeat",
    "RoomTags",
    "RoomNoteEditor",
    "RoomChart",
    "RoomPlace",
    "RoomPhotoViewer",
    "RoomNotice",
    "RoomTrashRow",
];

fn controls(room: &wire::Room) -> Vec<(String, Control, String)> {
    let all = nodes(room);
    let mut out = Vec::new();
    for (at, node) in all.iter().enumerate() {
        if node.off {
            continue;
        }
        let opens_menu = matches!(node.name.as_str(), "RoomKey" | "RoomMenuItem")
            && all.iter().any(|n| {
                n.parent == Some(at) && matches!(n.name.as_str(), "RoomMenu" | "RoomMenuItem")
            });
        for (field, id) in &node.text {
            // These callbacks belong to a typed draft, never a tap on an idle page.
            // Exercise both paths after a change in refused_autosave.
            if node.name == "RoomInlineText"
                && matches!(
                    field.as_str(),
                    "finish_selector_id" | "autosave_selector_id"
                )
            {
                continue;
            }
            if opens_menu
                || !field.ends_with("selector_id")
                || id.is_empty()
                || matches!(field.as_str(), "anchor_selector_id" | "more_selector_id")
            {
                continue;
            }
            if field == "selector_id" && CONTAINERS.contains(&node.name.as_str()) {
                continue;
            }
            let label = get(node, "label").to_owned();
            let mut push = |control| out.push((id.clone(), control, label.clone()));
            if node.parent.is_some_and(|up| all[up].name == "RoomNoteKey") {
                // The editor sends a key with its selection, and a key that opens a menu sends nothing.
                if let Some(key) = note_key(room, id) {
                    push(key);
                }
                continue;
            }
            if field == "text_selector_id" || node.name == "RoomSearch" && field == "selector_id" {
                push(Control::Text);
            } else if node.name == "RoomFact"
                && field == "open_selector_id"
                && let Some(moment) = all
                    .iter()
                    .find(|n| n.parent == Some(at) && n.name == "RoomMoment")
            {
                // The calendar lives on the phone. Only the selected day reaches the core.
                let day = if get(moment, "value").starts_with("2027-01-15") {
                    "2027-01-16"
                } else {
                    "2027-01-15"
                };
                push(Control::PickDay(day.to_owned()));
            } else if node.name == "RoomPhotoGrid" && field == "select_selector_id" {
                // The grid sends a canvas event with a visible tile, never a bare tap.
                if let Some(wire::room::State::Ready(ready)) = &room.state
                    && let Some(thumb) = super::photo_lists::grids(&ready.blocks)
                        .into_iter()
                        .filter(|grid| grid.select_selector_id == *id)
                        .flat_map(|grid| &grid.sections)
                        .flat_map(|section| &section.tiles)
                        .filter(|tile| !tile.existing && !tile.selector_id.is_empty())
                        .find_map(|tile| tile.thumb.as_ref())
                {
                    push(Control::HoldPhoto(thumb.r#ref.clone()));
                }
            } else if node.name == "RoomField" && field == "selector_id" {
                let below = |name: &str| {
                    all.iter()
                        .enumerate()
                        .filter(|(_, n)| n.name == name)
                        .find(|(_, n)| {
                            let mut up = n.parent;
                            while let Some(p) = up {
                                if p == at {
                                    return true;
                                }
                                up = all[p].parent;
                            }
                            false
                        })
                        .map(|(i, _)| i)
                };
                if let Some(choice) = below("RoomChoice") {
                    for option in all.iter().filter(|n| n.parent == Some(choice)) {
                        push(Control::Option(get(option, "id").to_owned()));
                    }
                } else if below("RoomToggle").is_some() {
                    push(Control::Flag);
                } else if below("RoomText").is_some()
                    || below("RoomMoney").is_some()
                    || below("RoomSecret").is_some()
                {
                    push(Control::Text);
                }
            } else if node.name == "RoomChoice" {
                for option in all.iter().filter(|n| n.parent == Some(at)) {
                    push(Control::Option(get(option, "id").to_owned()));
                }
            } else {
                push(Control::Tap);
            }
        }
    }
    out
}

fn note_editor(room: &wire::Room) -> Option<&wire::RoomNoteEditor> {
    let Some(wire::room::State::Ready(ready)) = &room.state else {
        return None;
    };
    ready.blocks.iter().find_map(|block| match &block.kind {
        Some(wire::room_block::Kind::NoteEditor(editor)) => Some(&**editor),
        _ => None,
    })
}

fn note_key(room: &wire::Room, id: &str) -> Option<Control> {
    let editor = note_editor(room)?;
    let turns = editor.undo.iter().chain(&editor.redo);
    let keys = editor.keys.iter().flat_map(|place| &place.keys);
    let key = keys
        .chain(turns)
        .flat_map(|key| std::iter::once(key).chain(&key.menu))
        .find(|key| {
            key.menu.is_empty() && key.action.as_ref().is_some_and(|a| a.selector_id == id)
        })?;
    let formatted = wire::RoomNoteFormatted {
        format: key.format,
        seq: editor.accepted_seq + 1,
        rev: editor.rev,
        ..Default::default()
    };
    Some(Control::Format(editor.selector_id.clone(), formatted))
}

const HIDDEN: &[&str] = &[
    "selector_id",
    "key",
    "hue_key",
    "icon",
    "id",
    "value",
    "lens",
    "anchor_day",
    "day",
    "start",
    "end",
    "href",
    "url",
    "path",
    "hash",
    "content_hash",
    "route",
    "tag",
    "file_name",
];

fn uuid_at(text: &str) -> bool {
    text.as_bytes().windows(36).any(|w| {
        w.iter().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => *b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
    })
}

fn leak(text: &str) -> Option<&'static str> {
    if uuid_at(text) {
        return Some("raw id");
    }
    if text.contains("{\"") || text.contains("\":") {
        return Some("JSON");
    }
    if text
        .split_once('{')
        .and_then(|(_, rest)| rest.split_once('}'))
        .is_some_and(|(name, _)| {
            !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || c == '_')
        })
    {
        return Some("placeholder");
    }
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|w| matches!(w, "null" | "NaN" | "undefined"))
        .then_some("null/NaN")
}

fn looks(room: &wire::Room) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for node in nodes(room) {
        for (field, value) in &node.text {
            if HIDDEN.contains(&field.as_str())
                || field.ends_with("_id")
                || field.ends_with("_ids")
                || field.ends_with("_key")
                || field.ends_with("_hue")
                || field.ends_with("ref")
            {
                continue;
            }
            if let Some(kind) = leak(value) {
                out.push((
                    "leak".to_owned(),
                    format!("{kind} in {}.{field}: {value}", node.name),
                ));
            }
        }
        let labelled = matches!(
            node.name.as_str(),
            "RoomKey" | "RoomBarKey" | "RoomMenuItem" | "RoomAction" | "RoomTab" | "RoomBack"
        );
        let close = node.name == "RoomBack" && room.kind == wire::RoomKind::Sheet as i32;
        if labelled
            && !close
            && !get(&node, "selector_id").is_empty()
            && get(&node, "label").is_empty()
        {
            out.push((
                "empty-label".to_owned(),
                format!("{} #{}", node.name, get(&node, "selector_id")),
            ));
        }
    }
    match &room.state {
        Some(wire::room::State::Ready(ready)) => {
            if ready.blocks.is_empty() && room.foot.is_none() && room.search.is_none() {
                out.push(("blank".to_owned(), "no content".to_owned()));
            }
            if room.search.is_none()
                && room
                    .band
                    .as_ref()
                    .is_some_and(|band| !band.search_selector_id.is_empty())
            {
                out.push(("dead-search".to_owned(), "Search opens nothing".to_owned()));
            }
        }
        Some(wire::room::State::Failed(failed)) => {
            if failed.sentence.is_empty() || failed.retry_selector_id.is_empty() {
                out.push(("blank".to_owned(), "failure without Retry".to_owned()));
            }
        }
        _ => out.push(("blank".to_owned(), "still loading".to_owned())),
    }
    out
}

/// Answered out of sight.
const ANSWERS_UNSEEN: &[&str] = &[
    "more/follow-",
    "more/vitals",
    "selection/all",
    "filter/select",
];

fn must_answer(room: &wire::Room, id: &str) -> bool {
    if ANSWERS_UNSEEN.iter().any(|known| id.contains(known)) {
        return false;
    }
    nodes(room).iter().any(|node| {
        node.name == "RoomMenuItem" && !node.off && !node.chosen && get(node, "selector_id") == id
    })
}

/// A route or selector with its ids, category names included, replaced.
fn shape(key: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in key.split(['/', ':']) {
        let id = part.len() > 3 && part.chars().any(|c| c.is_ascii_digit()) && part.contains('-')
            || part.len() > 20
            || !part.is_empty() && part.chars().all(|c| c.is_ascii_digit())
            || matches!(parts.last(), Some(&("category" | "cat")));
        parts.push(if id { "*" } else { part });
    }
    parts.join("/")
}

fn app_of(key: &str) -> &str {
    let head = key.split('/').next().unwrap_or(key);
    match head {
        "person" => "people",
        head if ROOTS.contains(&head) => head,
        _ => "home",
    }
}

struct Phone {
    handle: Handle,
    faults: Arc<Faults>,
}

struct Shown {
    instance: u64,
    depth: u32,
    movement: i32,
    room: wire::Room,
}

struct Answer {
    shown: Vec<Shown>,
    effects: Vec<wire::ShellEffect>,
}

impl Phone {
    fn open_at(path: &Path) -> Self {
        let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
            .expect("phrase")
            .seed();
        let handle = Core::open(
            CoreConfig::new(path.join("vault.db"))
                .for_fast_test()
                .with_seed(seed, 0)
                .with_clock(
                    Arc::new(FixedClock::at(NOW)),
                    Arc::new(SeededIds::new("walk")),
                ),
        )
        .expect("core opens");
        let faults = Arc::new(Faults::default());
        handle.attach_rooms(Arc::new(Flaky {
            inner: RoomRuntime::new(centraid_screens::room::shell::registry()),
            faults: Arc::clone(&faults),
        }));
        Self { handle, faults }
    }

    fn request(&self, kind: wire::room_request::Kind) -> std::result::Result<Answer, String> {
        let call = catch_unwind(AssertUnwindSafe(|| {
            self.handle.call(&wire::Request {
                kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                    kind: Some(kind),
                })),
            })
        }))
        .map_err(|_| "panic".to_owned())?
        .map_err(|error| format!("refused: {error}"))?;
        let Some(wire::response::Kind::Room(mut response)) = call.kind else {
            return Err("not a room response".to_owned());
        };
        for page in &mut response.shown {
            if page.room.as_ref().is_some_and(|room| {
                room.key == "photos" && matches!(room.state, Some(wire::room::State::Loading(_)))
            }) {
                self.answer_empty_library(page)?;
            }
        }
        Ok(Answer {
            shown: response
                .shown
                .into_iter()
                .map(|s| Shown {
                    instance: s.instance,
                    depth: s.depth,
                    movement: s.transition,
                    room: s.room.unwrap_or_default(),
                })
                .collect(),
            effects: response.effects,
        })
    }

    fn answer_empty_library(&self, page: &mut wire::RoomShown) -> std::result::Result<(), String> {
        use wire::event::Kind;
        while let Some(event) = self
            .handle
            .next_event(std::time::Duration::ZERO)
            .map_err(|e| e.to_string())?
        {
            match event.kind {
                Some(Kind::Effect(effect)) => {
                    let Some(wire::shell_effect::Kind::StoreRead(read)) = effect.kind else {
                        continue;
                    };
                    if read.system != "camera_roll" {
                        continue;
                    }
                    let answer = self.handle.call(&wire::Request {
                        kind: Some(wire::request::Kind::Follow(wire::FollowRequest {
                            verb: wire::FollowVerb::Pass as i32,
                            system: read.system,
                            ask_id: effect.effect_id,
                            grant: wire::FollowGrant::Granted as i32,
                            input_json: json!({
                                "origin":{"ref":"camera-roll","label":"Photos","cursor":""},
                                "records":[],"metadata_only":true,"complete":true,"has_more":false
                            }).to_string(),
                            ..Default::default()
                        })),
                    }).map_err(|e| e.to_string())?;
                    if !matches!(answer.kind, Some(wire::response::Kind::Follow(ref result)) if !result.declined && !result.stale)
                    {
                        return Err("the empty photo library was refused".into());
                    }
                }
                Some(Kind::Room(shown))
                    if shown.instance == page.instance && shown.revision > page.revision =>
                {
                    *page = *shown;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn open(&self, key: &str, root: bool) -> std::result::Result<Shown, String> {
        self.request(wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: "home".to_owned(),
            root,
            ..Default::default()
        }))?
        .shown
        .into_iter()
        .next()
        .ok_or_else(|| "nothing shown".to_owned())
    }

    fn send(&self, instance: u64, event: E) -> std::result::Result<Answer, String> {
        self.request(wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent { kind: Some(event) }),
        }))
    }

    fn tap(&self, instance: u64, id: &str) -> std::result::Result<Answer, String> {
        self.send(
            instance,
            E::Tap(wire::RoomTap {
                selector_id: id.to_owned(),
                ..Default::default()
            }),
        )
    }

    fn act(
        &self,
        instance: u64,
        id: &str,
        control: &Control,
        text: &str,
    ) -> std::result::Result<Answer, String> {
        use wire::room_change::Value as V;
        let value = match control {
            Control::Tap => return self.tap(instance, id),
            Control::HoldPhoto(photo) => {
                return self.send(
                    instance,
                    E::Canvas(wire::RoomCanvasEvent {
                        selector_id: id.to_owned(),
                        kind: Some(wire::room_canvas_event::Kind::PhotoRun(
                            wire::RoomPhotoRunPicked {
                                photo_ids: vec![photo.clone()],
                                picked: true,
                            },
                        )),
                    }),
                );
            }
            Control::Format(editor, format) => {
                return self.send(
                    instance,
                    E::Canvas(wire::RoomCanvasEvent {
                        selector_id: editor.clone(),
                        kind: Some(wire::room_canvas_event::Kind::NoteFormat(*format)),
                    }),
                );
            }
            Control::PickDay(day) => V::Moment(day.clone()),
            Control::Text => V::Text(text.to_owned()),
            Control::Option(option) => V::Option(option.clone()),
            Control::Flag => V::Flag(true),
        };
        self.send(
            instance,
            E::Change(wire::RoomChange {
                selector_id: id.to_owned(),
                seq: 9,
                value: Some(value),
            }),
        )
    }

    fn unlock(&self) {
        let Ok(wall) = self.open("locker", true) else {
            return;
        };
        let Ok(answer) = self.tap(wall.instance, "wall/unlock") else {
            return;
        };
        for effect in answer.effects {
            if matches!(&effect.kind, Some(wire::shell_effect::Kind::OwnerCheck(c)) if !c.cancel) {
                let _ = self.send(
                    wall.instance,
                    E::EffectResult(wire::ShellEffectResult {
                        effect_id: effect.effect_id,
                        outcome: Some(wire::shell_effect_result::Outcome::Owner(
                            wire::ShellOwner {
                                passed: true,
                                ..Default::default()
                            },
                        )),
                    }),
                );
            }
        }
    }

    /// The room `key` over its app's first page, after the taps that lead to one of its states.
    fn reach(&self, key: &str, taps: &[String]) -> std::result::Result<Shown, String> {
        if key.starts_with("locker") {
            self.unlock();
        }
        let root = app_of(key);
        let mut at = self.open(root, true)?;
        if key != root {
            at = self.open(key, false)?;
        }
        for id in taps {
            if let Some(next) = self.press(&at, id)?.shown.pop() {
                at = next;
            }
        }
        Ok(at)
    }

    fn press(&self, at: &Shown, id: &str) -> std::result::Result<Answer, String> {
        let control = note_key(&at.room, id).unwrap_or(Control::Tap);
        self.act(at.instance, id, &control, "")
    }

    fn command(&self, name: &str, input: Value, key: &str) -> Value {
        super::room_support::command(&self.handle, name, input, key)
    }
}

#[derive(Default)]
struct Report {
    problems: BTreeMap<(String, String), String>,
    pages: BTreeMap<String, (Way, String)>,
}

impl Report {
    fn add(&mut self, route: &str, check: &str, detail: impl Into<String>) {
        self.problems
            .entry((shape(route), check.to_owned()))
            .or_insert_with(|| detail.into());
    }

    fn page(&mut self, key: &str, room: &wire::Room, way: (&str, &[String])) {
        let title = room.header.as_ref().map_or("", |h| h.title.as_str());
        self.pages.entry(shape(key)).or_insert_with(|| {
            let way = (way.0.to_owned(), way.1.to_vec());
            (way, title.chars().take(40).collect())
        });
        for (check, detail) in looks(room) {
            self.add(key, &check, detail);
        }
    }

    fn merge(&mut self, other: Self) {
        for (k, v) in other.problems {
            self.problems.entry(k).or_insert(v);
        }
        for (k, v) in other.pages {
            self.pages.entry(k).or_insert(v);
        }
    }
}

const ODD: &str = "Zoë 🎉 long long long long long long long long long long long long long long long long long long long long long long long long long long long long long long long long long long long long long long long long long long long long long long long long long long long long long long long long long long end";

type Way = (String, Vec<String>);

fn walk(phone: &Phone, seeds: &[String]) -> Report {
    let mut report = Report::default();
    let mut queue: VecDeque<Way> = seeds.iter().map(|k| (k.clone(), Vec::new())).collect();
    let mut tried = BTreeSet::new();
    let mut queued: BTreeMap<String, usize> = BTreeMap::new();
    let mut walked = 0;
    while let Some((seed, path)) = queue.pop_front() {
        if walked == PAGES_PER_APP {
            report.add(&seed, "bound", "page bound reached");
            break;
        }
        walked += 1;
        let page = match phone.reach(&seed, &path) {
            Ok(page) => page,
            Err(error) => {
                report.add(&seed, "open", error);
                continue;
            }
        };
        let here = page.room.key.clone();
        report.page(&here, &page.room, (&seed, &path));
        let mut order = controls(&page.room);
        order.sort_by_key(|(id, ..)| {
            let verb = id.rsplit('/').next().unwrap_or(id);
            ["restore", "trash", "delete", "empty", "archive"]
                .iter()
                .any(|w| verb.contains(w))
        });
        for (id, control, label) in order {
            if !tried.insert((shape(&here), shape(&id), control.name())) {
                continue;
            }
            let Ok(at) = phone.reach(&seed, &path) else {
                continue;
            };
            if !controls(&at.room).iter().any(|(i, _, _)| *i == id) {
                continue;
            }
            let answer = match phone.act(at.instance, &id, &control, ODD) {
                Ok(answer) => answer,
                Err(error) => {
                    report.add(&here, "event", format!("#{id} {label:?}: {error}"));
                    continue;
                }
            };
            if let Control::PickDay(day) = &control {
                let answered =
                    answer.shown.last().is_some_and(|shown| {
                        shown.instance == at.instance
                            && shown.room.status_line.as_ref().is_some_and(|line| {
                                line.refused || !line.action_selector_id.is_empty()
                            })
                    });
                if !answered {
                    report.add(
                        &here,
                        "pick day",
                        format!("#{id} {day} needs Undo or a refusal"),
                    );
                }
            }
            if let Control::HoldPhoto(photo) = &control {
                let selected = answer.shown.last().is_some_and(|shown| {
                    let Some(wire::room::State::Ready(ready)) = &shown.room.state else {
                        return false;
                    };
                    super::photo_lists::grids(&ready.blocks)
                        .into_iter()
                        .filter(|grid| grid.selecting && grid.viewer.is_none())
                        .flat_map(|grid| &grid.sections)
                        .flat_map(|section| &section.tiles)
                        .filter(|tile| tile.selected)
                        .filter_map(|tile| tile.thumb.as_ref())
                        .map(|thumb| &thumb.r#ref)
                        .eq([photo])
                });
                if !selected {
                    report.add(
                        &here,
                        "long press",
                        "expected only the held photo to be selected",
                    );
                }
            }
            if control == Control::Tap
                && answer.effects.is_empty()
                && must_answer(&at.room, &id)
                && answer.shown.iter().all(|s| s.room == at.room)
            {
                report.add(&here, &format!("inert #{}", shape(&id)), label.clone());
            }
            let Some(next) = answer.shown.into_iter().last() else {
                if matches!(control, Control::Tap | Control::Format(..))
                    && answer.effects.is_empty()
                {
                    report.add(&here, &format!("dead #{}", shape(&id)), label);
                }
                continue;
            };
            let to = next.room.key.clone();
            let mut deeper = path.clone();
            let pressed = matches!(control, Control::Tap | Control::Format(..));
            if pressed {
                deeper.push(id.clone());
            }
            report.page(&to, &next.room, (&seed, &deeper));
            if to != at.room.key
                && next.movement == wire::RoomTransition::Push as i32
                && next.depth > at.depth
            {
                back(phone, &mut report, &at.room.key, &next);
            }
            let fresh = controls(&next.room)
                .iter()
                .any(|(i, c, _)| !tried.contains(&(shape(&to), shape(i), c.name())));
            let count = queued.entry(shape(&to)).or_default();
            if pressed
                && fresh
                && deeper.len() <= TAPS_DEEP
                && *count < PER_SHAPE
                && app_of(&to) == app_of(&seed)
            {
                *count += 1;
                queue.push_back((seed.clone(), deeper));
            }
        }
    }
    report
}

fn back(phone: &Phone, report: &mut Report, from: &str, child: &Shown) {
    let key = &child.room.key;
    let selector = child
        .room
        .header
        .as_ref()
        .and_then(|h| h.back.as_ref())
        .map(|b| b.selector_id.clone());
    let answer = match selector {
        Some(id) => phone.tap(child.instance, &id),
        None if child.room.kind != wire::RoomKind::PushedPage as i32 => {
            phone.send(child.instance, E::Dismissed(wire::RoomDismissed::default()))
        }
        None => return report.add(key, "back", format!("no Back (from {from})")),
    };
    match answer {
        Ok(answer) => {
            let to = answer.shown.first().map_or("", |s| s.room.key.as_str());
            if shape(to) != shape(from) {
                report.add(key, "back", format!("from {from} went to {to:?}"));
            }
        }
        Err(error) => report.add(key, "back", error),
    }
}

fn world(dir: &Path) {
    let world = include_str!("../../../../mobile/scripts/demo-world.json");
    centraid_demo::seed_with(
        &serde_json::from_str(world).expect("world"),
        &dir.join("vault.db"),
        &centraid_demo::Options {
            today: Some("2026-11-26".to_owned()),
            locker_seed: Some(centraid_demo::demo_seed().expect("seed")),
        },
    )
    .expect("the demo world seeds");
}

/// What the demo world holds none of: a workout, figures, a tag and an earlier Locker version.
/// Answers the pages to open directly: the odd records, edited so each has a history.
fn unseeded(phone: &Phone, routes: &[String]) -> Vec<String> {
    let item = "018f0000-0000-7000-8000-000000000002";
    let note = phone.command(
        "note.add",
        json!({ "title": "Tagged", "body": "x" }),
        "tagged",
    );
    for (n, (name, input)) in [
        (
            "workout.log",
            json!({ "type": "run", "starts": "2026-11-26T07:00:00.000Z", "ends": "2026-11-26T07:30:00.000Z", "title": "Morning loop" }),
        ),
        (
            "measurement.add",
            json!({ "metric": "steps", "day": "2026-11-26", "value": 8500 }),
        ),
        (
            "reading.add",
            json!({ "metric": "weight_kg", "at": "2026-11-25T08:00:00.000Z", "value": 62.0 }),
        ),
        ("tag.add", json!({ "ids": [note["id"]], "label": "trip" })),
        ("tag.add", json!({ "ids": [note["id"]], "label": "work" })),
        (
            "locker.add_item",
            json!({ "id": item, "title": "Modem", "type": "login" }),
        ),
        (
            "locker.edit_item",
            json!({ "id": item, "title": "Modem upstairs" }),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        phone.command(name, input, &format!("unseeded-{n}"));
    }
    let id = |route: &str| {
        routes
            .iter()
            .find(|r| r.starts_with(route))
            .and_then(|r| r.rsplit('/').next())
            .expect("an odd record")
            .to_owned()
    };
    let renamed: String = ODD.chars().skip(1).take(199).collect();
    for (name, input) in [
        (
            "transaction.edit",
            json!({ "id": id("money/txn/"), "title": renamed }),
        ),
        (
            "document.edit",
            json!({ "id": id("docs/doc/"), "title": renamed }),
        ),
        (
            "note.edit",
            json!({ "id": id("notes/note/"), "title": renamed, "body": "y" }),
        ),
    ] {
        phone.command(name, input, name);
    }
    vec![
        format!("locker/item/{item}"),
        format!("locker/item/{item}/versions"),
        format!("money/txn/{}/versions", id("money/txn/")),
        format!("notes/note/{}/versions", id("notes/note/")),
        format!("docs/doc/{}/versions", id("docs/doc/")),
    ]
}

/// One binned record per app, so each Trash has rows to restore and to delete.
fn trashed(phone: &Phone, account: &str) {
    let rows = [
        (
            "event.add",
            json!({ "title": "Binned", "starts": "2026-11-27T12:00", "ends": "2026-11-27T13:00", "timing": "floating" }),
        ),
        ("document.create_text", json!({ "title": "Binned" })),
        (
            "reading.add",
            json!({ "metric": "weight_kg", "at": "2026-11-26T08:00:00.000Z", "value": 61.0 }),
        ),
        (
            "locker.add_item",
            json!({ "id": "018f0000-0000-7000-8000-000000000001", "title": "Binned", "type": "login" }),
        ),
        (
            "transaction.add",
            json!({ "account_id": account, "posted_on": "2026-11-26", "amount": "0.01", "flow": "out", "title": "Binned" }),
        ),
        ("note.add", json!({ "title": "Binned", "body": "x" })),
        ("person.add", json!({ "title": "Binned" })),
        ("task.add", json!({ "title": "Binned" })),
    ];
    for (n, (name, input)) in rows.into_iter().enumerate() {
        let made = phone.command(name, input, &format!("bin-{n}"));
        let id = made["id"]
            .as_str()
            .or_else(|| made["created_ids"][0].as_str())
            .or_else(|| made["ids"][0].as_str())
            .unwrap_or_else(|| panic!("{name}: {made}"));
        phone.command(
            "entity.trash",
            json!({ "ids": [id] }),
            &format!("trash-{n}"),
        );
    }
}

/// The demo world plus a long name, emoji, empty fields, a huge amount and second pages.
fn odd_content(phone: &Phone) -> Vec<String> {
    let title: String = ODD.chars().take(200).collect();
    let mut routes = Vec::new();
    let mut make = |route: &str, name: &str, input: Value| {
        let n = routes.len();
        let made = phone.command(name, input, &format!("odd-{n}"));
        let id = made["id"]
            .as_str()
            .or_else(|| made["created_ids"][0].as_str())
            .or_else(|| made["ids"][0].as_str());
        routes.push(format!("{route}{}", id.unwrap_or("")));
        id.unwrap_or("").to_owned()
    };
    make(
        "notes/note/",
        "note.add",
        json!({ "title": title, "body": "" }),
    );
    make("person/", "person.add", json!({ "title": title }));
    make("reminders/task/", "task.add", json!({ "title": title }));
    make(
        "docs/doc/",
        "document.create_text",
        json!({ "title": title }),
    );
    make(
        "calendar/event/",
        "event.add",
        json!({ "title": title, "starts": "2026-11-26T12:00", "ends": "2026-11-26T13:00", "timing": "floating" }),
    );
    let account = make(
        "money/account/",
        "account.add",
        json!({ "title": ODD.chars().take(80).collect::<String>(), "type": "checking", "currency": "USD" }),
    );
    make(
        "money/txn/",
        "transaction.add",
        json!({ "account_id": account, "posted_on": "2026-11-26", "amount": "9999999999.99", "flow": "out", "title": title }),
    );
    for n in 0..55 {
        make(
            "notes/note/",
            "note.add",
            json!({ "title": format!("Note {n}"), "body": "x" }),
        );
        make(
            "people/person/",
            "person.add",
            json!({ "title": format!("Person {n}") }),
        );
        make(
            "reminders/task/",
            "task.add",
            json!({ "title": format!("Task {n}") }),
        );
        make(
            "money/txn/",
            "transaction.add",
            json!({ "account_id": account, "posted_on": "2026-11-20", "amount": "1.00", "flow": "out", "title": format!("Buy {n}") }),
        );
    }
    routes.truncate(7);
    let versioned = unseeded(phone, &routes);
    trashed(phone, &account);
    routes.extend(versioned);
    routes
}

fn seeds(app: &str, extra: &[String]) -> Vec<String> {
    let mut seeds = vec![app.to_owned()];
    // History first: a later seed's page may bin the record it belongs to.
    seeds.extend(
        extra
            .iter()
            .filter(|r| app_of(r) == app && r.ends_with("versions"))
            .cloned(),
    );
    if APPS_WITH_TRASH.contains(&app) {
        seeds.push(format!("{app}/trash"));
    }
    seeds.extend(
        extra
            .iter()
            .filter(|r| app_of(r) == app && !r.ends_with("versions"))
            .cloned(),
    );
    seeds
}

/// One app after another: side by side they only queue on SQLite's allocator lock.
fn each_app(mut run: impl FnMut(&str, &Path) -> Report) -> Report {
    let mut report = Report::default();
    for app in ROOTS.iter().filter(|app| !app.contains('/')) {
        let dir = tempfile::tempdir().expect("tempdir");
        report.merge(run(app, dir.path()));
    }
    report
}

fn walk_apps(filled: bool) -> Report {
    each_app(|app, dir| {
        let (phone, extra) = if filled {
            filled_phone(dir)
        } else {
            (empty_phone(dir), Vec::new())
        };
        let mut seeds = seeds(app, &extra);
        if app == "chat" {
            seeds.extend(["chat/threads".to_owned(), "chat/trash".to_owned()]);
        }
        walk(&phone, &seeds)
    })
}

fn copy(from: &Path, to: &Path) {
    if from.is_dir() {
        std::fs::create_dir_all(to).expect("dir");
        for entry in std::fs::read_dir(from).expect("read") {
            let name = entry.expect("entry").file_name();
            copy(&from.join(&name), &to.join(&name));
        }
    } else {
        std::fs::copy(from, to).expect("copy");
    }
}

/// The filled vault is seeded once a process and copied for each phone.
fn filled_phone(dir: &Path) -> (Phone, Vec<String>) {
    static SEEDED: OnceLock<(tempfile::TempDir, Vec<String>)> = OnceLock::new();
    let open = |dir: &Path| {
        let phone = Phone::open_at(dir);
        phone
            .handle
            .open_own_bytes(dir.join("vault.bytes"))
            .expect("bytes");
        phone
    };
    let (template, routes) = SEEDED.get_or_init(|| {
        let template = tempfile::tempdir().expect("tempdir");
        world(template.path());
        let phone = open(template.path());
        let routes = odd_content(&phone);
        phone.handle.close();
        phone.handle.close_file().expect("closes");
        (template, routes)
    });
    copy(template.path(), dir);
    (open(dir), routes.clone())
}

fn empty_phone(dir: &Path) -> Phone {
    let phone = Phone::open_at(dir);
    phone
        .handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("founded");
    phone
}

fn settle(state: &str, report: &Report) -> Vec<String> {
    let dump = std::env::var_os("WALK_DUMP").is_some();
    if dump {
        for (shape, (key, title)) in &report.pages {
            println!("PAGE {state} {shape} {title:?} {key:?}");
        }
    }
    report
        .problems
        .iter()
        .map(|((route, check), detail)| {
            if dump {
                println!("PROBLEM {state} {route} [{check}] {detail}");
            }
            format!("{state} {route} [{check}] {detail}")
        })
        .collect()
}

fn check(failures: Vec<String>) {
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[test]
fn every_room_of_an_empty_vault() {
    let report = walk_apps(false);
    check(settle("empty", &report));
}

/// How many of the page's text inputs still hold what was typed.
fn typed(room: &wire::Room) -> usize {
    nodes(room)
        .iter()
        .filter(|n| matches!(n.name.as_str(), "RoomText" | "RoomSecret"))
        .filter(|n| get(n, "value").contains("Zoë"))
        .count()
}

fn says_no(room: &wire::Room) -> bool {
    room.status_line.as_ref().is_some_and(|line| line.refused)
        || nodes(room).iter().any(|n| {
            !get(n, "error").is_empty()
                || n.name.ends_with("Autosave") && !get(n, "sentence").is_empty()
        })
}

fn explicit_save(room: &wire::Room) -> (String, String) {
    nodes(room)
        .iter()
        .find(|n| n.name == "RoomExplicitSave")
        .map(|n| {
            (
                get(n, "save_selector_id").to_owned(),
                get(n, "save_label").to_owned(),
            )
        })
        .unwrap_or_default()
}

fn refused_room(phone: &Phone, seed: &str, path: &[String]) -> std::result::Result<Shown, String> {
    let before = path.len().saturating_sub(1);
    let refused = match path.last() {
        None => phone.open(app_of(seed), true).and_then(|_| {
            phone.faults.read.store(true, Ordering::SeqCst);
            phone.open(seed, seed == app_of(seed))
        }),
        Some(last) => phone.reach(seed, &path[..before]).and_then(|at| {
            phone.faults.read.store(true, Ordering::SeqCst);
            let answer = phone.press(&at, last)?;
            Ok(answer.shown.into_iter().last().unwrap_or(at))
        }),
    };
    phone.faults.read.store(false, Ordering::SeqCst);
    refused
}

fn ways_out(room: &wire::Room) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    for node in nodes(room) {
        let field = match node.name.as_str() {
            "RoomBack" => "selector_id",
            "RoomBand" => "home_selector_id",
            "RoomTab" if !node.chosen => "selector_id",
            "RoomExplicitSave" => "cancel_selector_id",
            "RoomSearch" => "close_selector_id",
            _ => continue,
        };
        let id = get(&node, field);
        if !id.is_empty() {
            out.push((format!("{} #{}", node.name, shape(id)), Some(id.to_owned())));
        }
    }
    if matches!(
        room.kind(),
        wire::RoomKind::Sheet | wire::RoomKind::Stage | wire::RoomKind::Drawer
    ) {
        out.push(("dismissal".to_owned(), None));
    }
    out
}

fn leave_refused(phone: &Phone, report: &mut Report, key: &str, way: &Way, failed: &wire::Room) {
    if failed.key == "home" {
        return;
    }
    let ways = ways_out(failed);
    if ways.is_empty() {
        return report.add(key, "no-way-out", "a failed page with no way to leave it");
    }
    for (name, selector) in ways {
        let Ok(at) = refused_room(phone, &way.0, &way.1) else {
            continue;
        };
        phone.faults.read.store(true, Ordering::SeqCst);
        let answer = match &selector {
            Some(id) => phone.tap(at.instance, id),
            None => phone.send(at.instance, E::Dismissed(wire::RoomDismissed::default())),
        };
        phone.faults.read.store(false, Ordering::SeqCst);
        match answer {
            Ok(answer)
                if !answer.effects.is_empty()
                    || answer.shown.last().is_some_and(|next| {
                        next.room.key != at.room.key
                            || next.room.search.as_ref().is_none_or(|search| !search.open)
                                && at.room.search.as_ref().is_some_and(|search| search.open)
                    }) => {}
            other => report.add(
                key,
                &format!("way-out {name}"),
                other.err().unwrap_or_else(|| "went nowhere".to_owned()),
            ),
        }
    }
}

fn dead_controls(phone: &Phone, report: &mut Report, key: &str, way: &Way, failed: &wire::Room) {
    let mut drawn: Vec<(String, Control)> = controls(failed)
        .into_iter()
        .map(|(id, control, _)| (id, control))
        .collect();
    for node in nodes(failed) {
        let more = get(&node, "more_selector_id");
        let menu = failed.band.as_ref().and_then(|band| band.more.as_ref());
        if !more.is_empty() && menu.is_none() {
            drawn.push((more.to_owned(), Control::Tap));
        }
    }
    let settled: Vec<String> = nodes(failed)
        .iter()
        .filter(|n| n.name == "RoomTab" && n.chosen || n.name == "RoomFailed")
        .flat_map(|n| [get(n, "selector_id"), get(n, "retry_selector_id")])
        .map(str::to_owned)
        .collect();
    let from_more: BTreeSet<&str> = failed
        .band
        .iter()
        .filter_map(|band| band.more.as_ref())
        .flat_map(|menu| &menu.sections)
        .flat_map(|section| &section.items)
        .map(|item| item.selector_id.as_str())
        .collect();
    for (id, control) in drawn {
        // A closed Locker answers each of its pages with its wall.
        if settled.contains(&id)
            || from_more.contains(id.as_str())
                && (failed.key == "locker" || ANSWERS_UNSEEN.iter().any(|known| id.contains(known)))
        {
            continue;
        }
        let Ok(at) = refused_room(phone, &way.0, &way.1) else {
            continue;
        };
        phone.faults.read.store(true, Ordering::SeqCst);
        let answer = phone.act(at.instance, &id, &control, "Zoë");
        phone.faults.read.store(false, Ordering::SeqCst);
        match answer {
            Ok(answer)
                if !answer.effects.is_empty()
                    || answer
                        .shown
                        .last()
                        .is_some_and(|next| body(&next.room) != body(&at.room)) => {}
            other => report.add(
                key,
                &format!("dead #{}", shape(&id)),
                other.err().unwrap_or_else(|| "did nothing".to_owned()),
            ),
        }
    }
}

fn refused_pages(phone: &Phone, report: &mut Report, ways: &[(String, Way)]) {
    for (key, (seed, path)) in ways {
        let Ok(filled) = phone.reach(seed, path) else {
            continue;
        };
        let refused = refused_room(phone, seed, path);
        let refused = match refused {
            Ok(shown) => shown,
            Err(error) => {
                report.add(key, "read-open", error);
                continue;
            }
        };
        report.page(key, &refused.room, (seed, path));
        match &refused.room.state {
            Some(wire::room::State::Failed(failed)) => {
                let way = (seed.clone(), path.clone());
                leave_refused(phone, report, key, &way, &refused.room);
                dead_controls(phone, report, key, &way, &refused.room);
                let Ok(refused) = refused_room(phone, seed, path) else {
                    continue;
                };
                match phone.tap(refused.instance, &failed.retry_selector_id) {
                    Ok(answer)
                        if answer.shown.last().is_some_and(|s| {
                            matches!(s.room.state, Some(wire::room::State::Ready(_)))
                        }) => {}
                    other => report.add(
                        key,
                        "retry",
                        other.err().unwrap_or_else(|| "did not recover".to_owned()),
                    ),
                }
            }
            _ => {
                let empties = |room: &wire::Room| {
                    nodes(room)
                        .iter()
                        .filter(|n| n.name == "RoomEmpty")
                        .map(|n| get(n, "title").to_owned())
                        .collect::<Vec<_>>()
                };
                if empties(&refused.room) != empties(&filled.room) {
                    report.add(
                        key,
                        "read-as-empty",
                        format!("{:?}", empties(&refused.room)),
                    );
                }
            }
        }
    }
}

fn refused_saves(phone: &Phone, report: &mut Report, ways: &[(String, Way)]) {
    for (key, (seed, path)) in ways {
        let Ok(page) = phone.reach(seed, path) else {
            continue;
        };
        refused_autosave(phone, report, key, (seed, path));
        let form = controls(&page.room).iter().any(|(id, c, _)| {
            (matches!(c, Control::Text | Control::Flag | Control::Option(_))
                && !id.starts_with("search"))
                || id == "confirm/yes"
        });
        if !form && !key.contains('*') {
            continue;
        }
        let mut seen = BTreeSet::new();
        for (id, control, label) in controls(&page.room) {
            if !seen.insert(shape(&id)) {
                continue;
            }
            let (save, save_label) = explicit_save(&page.room);
            let drops = [
                "back",
                "cancel",
                "close",
                "done",
                "confirm/no",
                "average",
                "remove",
            ];
            let close = drops.iter().any(|w| id.to_lowercase().contains(w))
                || id == save && save_label == "Done";
            if control != Control::Tap || close {
                continue;
            }
            let Ok(at) = phone.reach(seed, path) else {
                continue;
            };
            let mut room = at.room.clone();
            let fields = nodes(&at.room);
            let mut drafted_inline = false;
            for (field, control, _) in controls(&at.room) {
                if control == Control::Text
                    && !field.starts_with("search")
                    && let Ok(answer) = phone.act(at.instance, &field, &control, "Zoë")
                    && let Some(shown) = answer.shown.into_iter().last()
                {
                    room = shown.room;
                    // Switching inline fields commits the first one. Keep a single draft
                    // until the refused tap, so preparing this case never changes the fixture.
                    if inline_editor(&fields, &field).is_some() {
                        drafted_inline = true;
                        break;
                    }
                }
            }
            let before = typed(&room);
            phone.faults.save.store(true, Ordering::SeqCst);
            let answer = phone.tap(at.instance, &id);
            if drafted_inline {
                discard_inline(phone, report, key, &at, &id);
            }
            phone.faults.save.store(false, Ordering::SeqCst);
            let answer = match answer {
                Ok(answer) => answer,
                Err(error) => {
                    report.add(key, "save-event", format!("#{id}: {error}"));
                    continue;
                }
            };
            let Some(next) = answer.shown.into_iter().last() else {
                continue;
            };
            let line = next.room.status_line.as_ref();
            if let Some(line) = line.filter(|l| !l.refused && !l.action_selector_id.is_empty()) {
                report.add(
                    key,
                    "save-claimed",
                    format!("#{id}: {:?} with every save refused", line.sentence),
                );
            }
            // The link sheet hands its words to the note under it, which then says they are unsaved.
            let handed_on = note_editor(&next.room).is_some_and(|editor| {
                editor.body.contains("Zoë") && editor.autosave.as_ref().is_some_and(|a| a.refused)
            });
            if before > 0 && next.movement == wire::RoomTransition::Pop as i32 && !handed_on {
                report.add(
                    key,
                    "save-lost",
                    format!("#{id} {label:?} left the page with typed text"),
                );
            } else if next.room.key == room.key && typed(&next.room) < before {
                report.add(
                    key,
                    "save-cleared",
                    format!("#{id} {label:?} cleared typed text"),
                );
            } else if before > 0 && id == save && next.room.key == room.key && !says_no(&next.room)
            {
                report.add(key, "save-silent", format!("#{id}: refused without a word"));
            }
        }
    }
}

// Opening the next case retries an unfinished write. Leave through Back and Discard
// while the fault is still active, so that later cases see the original revision.
fn discard_inline(phone: &Phone, report: &mut Report, key: &str, at: &Shown, id: &str) {
    let leave = phone.tap(at.instance, "back").and_then(|mut reply| {
        let question = reply.shown.pop().ok_or("no discard question")?;
        if question.room.key != format!("{}/discard", at.room.key) {
            return Err(format!("expected discard, got {}", question.room.key));
        }
        phone.tap(question.instance, "confirm/yes")
    });
    match leave {
        Ok(answer) if answer.shown.iter().any(|s| s.instance != at.instance) => {}
        Ok(_) => report.add(key, "inline-discard", format!("#{id} stayed on the draft")),
        Err(error) => report.add(key, "inline-discard", format!("#{id}: {error}")),
    }
}

/// Native editors send a change first, then fire the prose timer or finish a single value.
fn inline_editor<'a>(all: &'a [Node], id: &str) -> Option<&'a Node> {
    let field = all
        .iter()
        .find(|n| n.name == "RoomField" && get(n, "selector_id") == id)?;
    let editor = &all[field.parent?];
    (editor.name == "RoomInlineText").then_some(editor)
}

/// Simulate each field's save boundary with writes refused.
fn refused_autosave(phone: &Phone, report: &mut Report, key: &str, way: (&str, &[String])) {
    let Ok(page) = phone.reach(way.0, way.1) else {
        return;
    };
    let all = nodes(&page.room);
    let immediate = all.iter().any(|n| {
        n.name.ends_with("Autosave") && n.parent.is_none_or(|p| all[p].name != "RoomInlineText")
    });
    if !immediate && !all.iter().any(|n| n.name == "RoomInlineText") {
        return;
    }
    for (id, control, _) in controls(&page.room) {
        if matches!(control, Control::Tap | Control::HoldPhoto(_)) || id.starts_with("search") {
            continue;
        }
        let editor = inline_editor(&all, &id);
        let mut actions = Vec::new();
        if let Some(editor) = editor {
            actions.push(Some(get(editor, "finish_selector_id")));
            let timer = get(editor, "autosave_selector_id");
            if !timer.is_empty() {
                actions.push(Some(timer));
            }
        } else if immediate {
            actions.push(None);
        }
        for commit in actions {
            let Ok(at) = phone.reach(way.0, way.1) else {
                continue;
            };
            phone.faults.save.store(true, Ordering::SeqCst);
            let answer = phone
                .act(at.instance, &id, &control, "Zoë")
                .and_then(|changed| match commit {
                    Some(action) => phone.tap(at.instance, action),
                    None => Ok(changed),
                });
            if let Some(action) = commit {
                discard_inline(phone, report, key, &at, action);
            }
            phone.faults.save.store(false, Ordering::SeqCst);
            match answer.map(|a| a.shown.into_iter().last()) {
                // A key that opens a sheet or leaves the words alone has nothing to save.
                Ok(Some(next))
                    if matches!(control, Control::Format(..))
                        && note_editor(&next.room).is_none_or(|now| {
                            note_editor(&at.room).is_some_and(|was| was.body == now.body)
                        }) => {}
                Ok(Some(next)) => {
                    if control == Control::Text && typed(&next.room) == 0 {
                        report.add(
                            key,
                            "autosave-cleared",
                            format!("#{id} lost the typed text"),
                        );
                    } else if !says_no(&next.room) {
                        report.add(
                            key,
                            "autosave-silent",
                            format!("#{id}: no word of a refusal"),
                        );
                    }
                }
                Ok(None) if commit.is_some() => {
                    report.add(
                        key,
                        "autosave-silent",
                        format!("#{id}: no reply to inline save"),
                    );
                }
                Ok(None) => {}
                Err(error) => report.add(key, "autosave-event", format!("#{id}: {error}")),
            }
        }
    }
}

#[test]
fn every_room_of_a_filled_vault_then_with_reads_and_saves_refused() {
    let found = walk_apps(true);
    let mut failures = settle("filled", &found);
    let mut report = each_app(|app, dir| {
        let (phone, _) = filled_phone(dir);
        let ways: Vec<(String, Way)> = found
            .pages
            .iter()
            .map(|(shape, (way, _))| (shape.clone(), way.clone()))
            .filter(|(_, way)| app_of(&way.0) == app)
            .collect();
        let mut report = Report::default();
        refused_pages(&phone, &mut report, &ways);
        refused_saves(&phone, &mut report, &ways);
        report
    });
    report
        .problems
        .retain(|(route, check), _| !found.problems.contains_key(&(route.clone(), check.clone())));
    failures.extend(settle("refused", &report));
    check(failures);
}

fn body(room: &wire::Room) -> String {
    let mut room = room.clone();
    room.status_line = None;
    centraid_screens::room::snapshot::render(&room)
}

/// Taps the first control whose words name a trash, and the confirmation when one is asked.
fn trash(phone: &Phone, key: &str) -> Option<Shown> {
    let at = phone.reach(key, &[]).ok()?;
    let found = controls(&at.room).into_iter().find(|(id, c, label)| {
        *c == Control::Tap
            && (label.contains("Trash")
                || label.contains("trash")
                || label == "Delete"
                || id.ends_with("trash"))
            && !id.contains("open")
    })?;
    let mut next = phone.tap(at.instance, &found.0).ok()?.shown.pop()?;
    let confirm = nodes(&next.room)
        .iter()
        .find(|n| n.name == "RoomConfirm")
        .map(|n| get(n, "confirm_selector_id").to_owned());
    if let Some(id) = confirm {
        next = phone.tap(next.instance, &id).ok()?.shown.pop()?;
    }
    Some(next)
}

#[test]
fn trash_then_undo_and_restore_give_back_the_same_record() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (phone, routes) = filled_phone(dir.path());
    let mut report = Report::default();
    for key in routes
        .iter()
        .filter(|r| !r.ends_with("versions") && !r.starts_with("locker"))
    {
        let before = body(&phone.reach(key, &[]).expect("item opens").room);
        let Some(after) = trash(&phone, key) else {
            report.add(key, "no-trash", "no trash control found");
            continue;
        };
        let undo = after
            .room
            .status_line
            .as_ref()
            .map(|l| l.action_selector_id.clone())
            .filter(|id| !id.is_empty());
        match undo {
            Some(id) => {
                let _ = phone.tap(after.instance, &id);
                if body(&phone.reach(key, &[]).expect("reopens").room) != before {
                    report.add(key, "undo", "the record differs after Undo");
                }
            }
            None => report.add(key, "no-undo", body(&after.room)),
        }
        if trash(&phone, key).is_none() {
            continue;
        }
        let bin = phone
            .reach(&format!("{}/trash", app_of(key)), &[])
            .expect("trash opens");
        let id = key.rsplit('/').next().unwrap_or(key);
        let restore = nodes(&bin.room)
            .iter()
            .filter(|n| n.name == "RoomTrashRow")
            .map(|n| get(n, "restore_selector_id").to_owned())
            .find(|selector| selector.contains(id));
        let Some(restore) = restore else {
            report.add(key, "restore", "not listed in Trash");
            continue;
        };
        let _ = phone.tap(bin.instance, &restore);
        if body(&phone.reach(key, &[]).expect("reopens").room) != before {
            report.add(key, "restore", "the record differs after Restore");
        }
    }
    check(settle("trash", &report));
}
