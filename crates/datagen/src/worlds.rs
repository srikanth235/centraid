use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use centraid_assist::ground::VaultMatch;
use centraid_assist::state::SessionState;
use centraid_assist::turn::VaultDoor;
use centraid_core::assist::door::CoreDoor;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_vault::bytes::BlobStore;
use centraid_vault::commands::money;
use centraid_vault::{Clock, CommandStatus, Ids, SeededIds, Vault};
use jiff::civil::Date;
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::synth::Split;
use crate::world_data::WORLD_SPECS;

pub const BASE_TRAIN_WORLD_COUNT: usize = 8;
pub const PROC_TRAIN_WORLD_START: usize = 10;
pub const PROC_TRAIN_WORLD_COUNT: usize = 24;
pub const PROC_VAL_WORLD_START: usize = 34;
pub const PROC_VAL_WORLD_COUNT: usize = 3;
pub const PROC_TEST_WORLD_START: usize = 37;
pub const PROC_TEST_WORLD_COUNT: usize = 3;
pub const VAL_WORLD_IDX: usize = 8;
pub const TEST_WORLD_IDX: usize = 9;

pub fn world_indices_for(split: Split, smoke: bool) -> Vec<usize> {
    if smoke {
        return match split {
            Split::Train => vec![0, PROC_TRAIN_WORLD_START],
            Split::Val => vec![VAL_WORLD_IDX],
            Split::Test => vec![TEST_WORLD_IDX],
        };
    }
    match split {
        Split::Train => (0..BASE_TRAIN_WORLD_COUNT)
            .chain(PROC_TRAIN_WORLD_START..PROC_TRAIN_WORLD_START + PROC_TRAIN_WORLD_COUNT)
            .collect(),
        Split::Val => std::iter::once(VAL_WORLD_IDX)
            .chain(PROC_VAL_WORLD_START..PROC_VAL_WORLD_START + PROC_VAL_WORLD_COUNT)
            .collect(),
        Split::Test => std::iter::once(TEST_WORLD_IDX)
            .chain(PROC_TEST_WORLD_START..PROC_TEST_WORLD_START + PROC_TEST_WORLD_COUNT)
            .collect(),
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PersonSeed {
    pub key: &'static str,
    pub title: &'static str,
    pub given: &'static str,
    pub family: &'static str,
    pub role: &'static str,
    pub org: &'static str,
    pub phone: Option<&'static str>,
    pub email: Option<&'static str>,
    pub handle: Option<&'static str>,
    pub birthday: Option<&'static str>,
    pub cadence_days: Option<i64>,
    pub starred: bool,
    pub trashed: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct TouchSeed {
    pub person_key: &'static str,
    pub kind: &'static str,
    pub at: &'static str,
    pub notes: &'static str,
}

#[derive(Debug, Clone, Copy)]
pub struct EventSeed {
    pub key: &'static str,
    pub title: &'static str,
    pub starts: &'static str,
    pub ends: &'static str,
    pub all_day: bool,
    pub location: &'static str,
    pub rule: Option<&'static str>,
    pub guest_key: Option<&'static str>,
    pub work_cal: bool,
    pub cancelled: bool,
    pub trashed: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct TaskSeed {
    pub key: &'static str,
    pub title: &'static str,
    pub due: Option<&'static str>,
    pub list_idx: usize,
    pub priority: Option<i64>,
    pub rule: Option<&'static str>,
    pub done: bool,
    pub starred: bool,
    pub archived: bool,
    pub trashed: bool,
    pub tag: Option<&'static str>,
}

#[derive(Debug, Clone, Copy)]
pub struct NoteSeed {
    pub key: &'static str,
    pub title: &'static str,
    pub body: &'static str,
    pub notebook_idx: usize,
    pub journal_on: Option<&'static str>,
    pub checklist_items: &'static [&'static str],
    pub starred: bool,
    pub archived: bool,
    pub trashed: bool,
    pub tag: Option<&'static str>,
}

#[derive(Debug, Clone, Copy)]
pub struct DocSeed {
    pub key: &'static str,
    pub title: &'static str,
    pub body: &'static str,
    pub folder_idx: usize,
    pub expires_on: Option<&'static str>,
    pub starred: bool,
    pub trashed: bool,
    pub tag: Option<&'static str>,
}

#[derive(Debug, Clone, Copy)]
pub struct PlaceSeed {
    pub title: &'static str,
    pub lat: f64,
    pub lon: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct PhotoSeed {
    pub title: &'static str,
    pub taken_at: &'static str,
    pub place_idx: Option<usize>,
    pub album_idx: Option<usize>,
    pub depicts_key: Option<&'static str>,
    pub starred: bool,
    pub trashed: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct AccountSeed {
    pub title: &'static str,
    pub kind: &'static str,
    pub opening: &'static str,
}

#[derive(Debug, Clone, Copy)]
pub struct BudgetSeed {
    pub category: &'static str,
    pub amount: &'static str,
    pub carry: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct WorkoutSeed {
    pub kind: &'static str,
    pub title: &'static str,
    pub starts: &'static str,
    pub moving_s: i64,
    pub distance_m: f64,
    pub energy_kcal: f64,
    pub heart_bpm: i64,
    pub climb_m: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct WorldSpec {
    pub id: &'static str,
    pub me: &'static str,
    pub city: &'static str,
    pub tz: &'static str,
    pub currency: &'static str,
    pub currency_sym: &'static str,
    pub trip_name: &'static str,
    pub cafe_name: &'static str,
    pub cafe_menu_title: &'static str,
    pub cafe_menu_body: &'static str,
    pub cafe_menu_item: &'static str,
    pub freq_shop: &'static str,
    pub biggest_shop: &'static str,
    pub grocery_shop: &'static str,
    pub fuel_shop: &'static str,
    pub transit_shop: &'static str,
    pub utility_shop: &'static str,
    pub pharmacy_shop: &'static str,
    pub landlord_shop: &'static str,
    pub salary_label: &'static str,
    pub twin_first: &'static str,
    pub twin_a_key: &'static str,
    pub twin_b_key: &'static str,
    pub extra_category: &'static str,
    pub task_lists: &'static [&'static str; 3],
    pub notebooks: &'static [&'static str; 3],
    pub folders: &'static [&'static str; 4],
    pub albums: &'static [&'static str; 3],
    pub tags: &'static [&'static str; 4],
    pub people: &'static [PersonSeed],
    pub touches: &'static [TouchSeed],
    pub events: &'static [EventSeed],
    pub tasks: &'static [TaskSeed],
    pub notes: &'static [NoteSeed],
    pub docs: &'static [DocSeed],
    pub places: &'static [PlaceSeed],
    pub photos: &'static [PhotoSeed],
    pub accounts: &'static [AccountSeed; 4],
    pub budgets: &'static [BudgetSeed],
    pub workouts: &'static [WorkoutSeed],
}

#[derive(Debug, Clone)]
pub struct PersonConfig {
    pub key: String,
    pub title: String,
    pub given: String,
    pub family: String,
    pub role: String,
    pub org: String,
    pub phone: Option<String>,
    pub email: Option<String>,
    pub handle: Option<String>,
    pub birthday: Option<String>,
    pub cadence_days: Option<i64>,
    pub starred: bool,
    pub trashed: bool,
}

#[derive(Debug, Clone)]
pub struct TouchConfig {
    pub person_key: String,
    pub kind: String,
    pub at: String,
    pub notes: String,
}

#[derive(Debug, Clone)]
pub struct EventConfig {
    pub key: String,
    pub title: String,
    pub starts: String,
    pub ends: String,
    pub all_day: bool,
    pub location: String,
    pub rule: Option<String>,
    pub guest_key: Option<String>,
    pub work_cal: bool,
    pub cancelled: bool,
    pub trashed: bool,
}

#[derive(Debug, Clone)]
pub struct TaskConfig {
    pub key: String,
    pub title: String,
    pub due: Option<String>,
    pub list_idx: usize,
    pub priority: Option<i64>,
    pub rule: Option<String>,
    pub done: bool,
    pub starred: bool,
    pub archived: bool,
    pub trashed: bool,
    pub tag: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NoteConfig {
    pub key: String,
    pub title: String,
    pub body: String,
    pub notebook_idx: usize,
    pub journal_on: Option<String>,
    pub checklist_items: Vec<String>,
    pub starred: bool,
    pub archived: bool,
    pub trashed: bool,
    pub tag: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DocConfig {
    pub key: String,
    pub title: String,
    pub body: String,
    pub folder_idx: usize,
    pub expires_on: Option<String>,
    pub starred: bool,
    pub trashed: bool,
    pub tag: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PlaceConfig {
    pub title: String,
    pub lat: f64,
    pub lon: f64,
}

#[derive(Debug, Clone)]
pub struct PhotoConfig {
    pub title: String,
    pub taken_at: String,
    pub place_idx: Option<usize>,
    pub album_idx: Option<usize>,
    pub depicts_key: Option<String>,
    pub starred: bool,
    pub trashed: bool,
}

#[derive(Debug, Clone)]
pub struct AccountConfig {
    pub title: String,
    pub kind: String,
    pub opening: &'static str,
}

#[derive(Debug, Clone)]
pub struct BudgetConfig {
    pub category: String,
    pub amount: &'static str,
    pub carry: bool,
}

#[derive(Debug, Clone)]
pub struct WorkoutConfig {
    pub kind: String,
    pub title: String,
    pub starts: String,
    pub moving_s: i64,
    pub distance_m: f64,
    pub energy_kcal: f64,
    pub heart_bpm: i64,
    pub climb_m: f64,
}

pub type SplitMerchantConfig = (String, String, i64, i64, i64, i64, String, String);

#[derive(Debug, Clone)]
pub struct WorldConfig {
    pub id: String,
    pub me: String,
    pub city: String,
    pub tz: String,
    pub currency: String,
    pub currency_sym: String,
    pub trip_name: String,
    pub cafe_name: String,
    pub cafe_menu_title: String,
    pub cafe_menu_body: String,
    pub cafe_menu_item: String,
    pub freq_shop: String,
    pub biggest_shop: String,
    pub grocery_shop: String,
    pub fuel_shop: String,
    pub transit_shop: String,
    pub utility_shop: String,
    pub pharmacy_shop: String,
    pub landlord_shop: String,
    pub salary_label: String,
    pub twin_first: String,
    pub twin_a_key: String,
    pub twin_b_key: String,
    pub extra_category: String,
    pub task_lists: [String; 3],
    pub notebooks: [String; 3],
    pub folders: [String; 4],
    pub albums: [String; 3],
    pub tags: [String; 4],
    pub people: Vec<PersonConfig>,
    pub touches: Vec<TouchConfig>,
    pub events: Vec<EventConfig>,
    pub tasks: Vec<TaskConfig>,
    pub notes: Vec<NoteConfig>,
    pub docs: Vec<DocConfig>,
    pub places: Vec<PlaceConfig>,
    pub photos: Vec<PhotoConfig>,
    pub accounts: [AccountConfig; 4],
    pub budgets: Vec<BudgetConfig>,
    pub workouts: Vec<WorkoutConfig>,
    pub ambiguous_shop: String,
    pub ambiguous_event_word: String,
    pub ambiguous_topic: String,
    pub ambiguous_topic_note_title: String,
    pub ambiguous_topic_doc_title: String,
    pub ambiguous_topic_task_title: String,
    pub ambiguous_event_titles: [String; 2],
    pub diary_event_title: String,
    pub diary_event_starts: String,
    pub diary_event_ends: String,
    pub trip_day_labels: Vec<String>,
    pub itinerary_doc_key: String,
    pub doc_clause_refs: Vec<(String, String)>,
    pub one_offs: Vec<(String, u32, i64, i64, Option<String>)>,
    pub split_merchants: Vec<SplitMerchantConfig>,
    pub organic_notes: Vec<(String, String)>,
    pub organic_tasks: Vec<String>,
    pub extra_tasks: (String, String),
    pub unfiled_photo: String,
    pub note_verbs: [String; 4],
    pub task_verbs: [String; 4],
    pub topic_nouns: [String; 4],
    pub chat_distractor_topics: Vec<String>,
    pub is_procedural: bool,
}

#[derive(Clone)]
pub struct MutableClock(pub Arc<AtomicI64>);

impl MutableClock {
    pub fn set_ms(&self, ms: i64) {
        self.0.store(ms, Ordering::SeqCst);
    }
}

impl Clock for MutableClock {
    fn now_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

#[derive(Debug, Clone)]
pub struct ResolvedItem {
    pub id: String,
    pub kind: String,
    pub title: String,
}

#[derive(Debug, Clone)]
pub struct SplitTxnSeed {
    pub item: ResolvedItem,
    pub cat1_title: String,
    pub amt1: String,
    pub cat2_title: String,
    pub amt2: String,
}

impl SplitTxnSeed {
    pub(crate) fn splits(&self) -> String {
        use centraid_assist::ast::{DoValue, Flow, RefTarget, Split};
        let part = |name: &String, amount: &String| Split {
            category_id: RefTarget::Name(name.clone()),
            amount: amount.clone(),
            flow: Flow::Out,
            memo: None,
        };
        DoValue::Splits(vec![
            part(&self.cat1_title, &self.amt1),
            part(&self.cat2_title, &self.amt2),
        ])
        .to_string()
    }
}

#[derive(Debug, Clone, Default)]
pub struct WorldEntities {
    pub by_key: BTreeMap<String, ResolvedItem>,
    pub list_ids: Vec<ResolvedItem>,
    pub notebook_ids: Vec<ResolvedItem>,
    pub folder_ids: Vec<ResolvedItem>,
    pub album_ids: Vec<ResolvedItem>,
    pub account_ids: Vec<ResolvedItem>,
    pub photo_ids: Vec<ResolvedItem>,
    pub place_ids: Vec<ResolvedItem>,
    pub workout_ids: Vec<ResolvedItem>,
    pub txn_ids: Vec<ResolvedItem>,
    pub uncat_txn_ids: Vec<ResolvedItem>,
    pub unique_txn_ids: Vec<ResolvedItem>,
    pub split_txns: Vec<SplitTxnSeed>,
    pub touch_ids: Vec<(ResolvedItem, String)>,
    pub custom_cat_ids: Vec<ResolvedItem>,
    pub unlinked_transfers: Vec<(ResolvedItem, ResolvedItem)>,
    pub linked_transfers: Vec<ResolvedItem>,
    pub rule_ids: Vec<ResolvedItem>,
    pub bg_note_ids: Vec<ResolvedItem>,
    pub bg_task_ids: Vec<ResolvedItem>,
    pub subtask_parents: Vec<ResolvedItem>,
}

pub struct SeededWorld {
    _dir: TempDir,
    pub spec: WorldConfig,
    clock: MutableClock,
    pub core: Handle,
    pub door: CoreDoor,
    pub entities: WorldEntities,
}

impl SeededWorld {
    pub fn set_anchor(&self, date: Date, hour: i8, minute: i8) -> Result<(), String> {
        let zone = jiff::tz::TimeZone::get(&self.spec.tz)
            .map_err(|e| format!("tz {}: {e}", self.spec.tz))?;
        let zoned = date
            .at(hour, minute, 0, 0)
            .to_zoned(zone)
            .map_err(|e| format!("anchor {date} {hour}:{minute}: {e}"))?;
        self.clock.set_ms(zoned.timestamp().as_millisecond());
        Ok(())
    }

    pub fn ground_matches(&self, user_text: &str, state: &SessionState) -> Vec<VaultMatch> {
        self.door.ground_matches(user_text, state, &self.spec.tz)
    }

    pub fn find_match_handle<'a>(
        matches: &'a [VaultMatch],
        kind: &str,
        item: &ResolvedItem,
    ) -> Option<&'a str> {
        matches
            .iter()
            .find(|m| {
                let kind_ok = m.kind == kind;
                if !kind_ok {
                    return false;
                }
                if !m.entity_id.is_empty() && !item.id.is_empty() {
                    m.entity_id == item.id
                } else {
                    m.title.eq_ignore_ascii_case(&item.title)
                }
            })
            .map(|m| m.handle.as_str())
    }
}

pub fn world_config(world_idx: usize) -> WorldConfig {
    if world_idx < WORLD_SPECS.len() {
        base_world_config(world_idx)
    } else {
        crate::world_pools::procedural_world_config(world_idx)
    }
}

fn base_world_config(world_idx: usize) -> WorldConfig {
    let s = &WORLD_SPECS[world_idx];
    let ambig_ev_words = [
        "catchup", "check", "update", "walk", "visit", "meetup", "planning", "chat", "tasting",
        "tour",
    ];
    let ambig_topics = [
        "purifier",
        "propane",
        "chimney",
        "radiator",
        "monsoon",
        "gutter",
        "thermostat",
        "marmalade",
        "sprinkler",
        "cardamom",
    ];
    let note_verbs: [[&str; 4]; 10] = [
        ["memo", "summary", "log", "jottings"],
        ["recap", "brief", "tracker", "outline"],
        ["pointer", "rundown", "clip", "scrap"],
        ["digest", "sheet", "docket", "record"],
        ["index", "roster", "scratch", "register"],
        ["folio", "ledger", "bulletin", "sketch"],
        ["chronicle", "minutes", "binder", "thread"],
        ["dossier", "archive", "notebook", "margin"],
        ["entry", "card", "excerpt", "primer"],
        ["folio", "logbook", "memoir", "journal"],
    ];
    let task_verbs: [[&str; 4]; 10] = [
        ["Ping", "Check", "Verify", "Remind"],
        ["Email", "Ring", "Message", "Remind"],
        ["Chase", "Confirm", "Sort", "Drop"],
        ["Collect", "Fetch", "Forward", "Hand"],
        ["Coordinate", "Settle", "Update", "Review"],
        ["Share", "Prep", "Clarify", "Lock"],
        ["Draft", "Flag", "Gather", "Track"],
        ["Align", "Bring", "Check-in", "Schedule"],
        ["Arrange", "Book", "Send", "Follow"],
        ["Verify", "Return", "Call", "Wrap"],
    ];
    let topic_nouns: [[&str; 4]; 10] = [
        ["flat", "tax", "bike", "coffee"],
        ["yard", "bill", "gear", "lunch"],
        ["keys", "lease", "train", "music"],
        ["roof", "route", "cards", "tea"],
        ["ferry", "paint", "meals", "pass"],
        ["cabin", "solar", "shoes", "cake"],
        ["stove", "tiles", "books", "coat"],
        ["hedge", "tools", "bread", "rail"],
        ["trail", "lamps", "pasta", "tent"],
        ["boats", "lamps", "spice", "rice"],
    ];
    let diary_titles = [
        "Journal recap call",
        "Diary note check",
        "Personal log sync",
        "Evening diary chat",
        "Journal outline slot",
        "Diary entry prep",
        "Log review check",
        "Sunday journal walk",
        "Morning log meetup",
        "Diary recap check",
    ];
    let chat_topics: Vec<String> = match world_idx {
        0 => vec![
            "coffee beans",
            "water purifier",
            "balcony ferns",
            "monsoon care",
        ],
        1 => vec!["brisket smoke", "air filter", "patio stone", "salsa ratios"],
        2 => vec!["cliff tides", "soda bread", "peat storage", "sash seals"],
        3 => vec![
            "sourdough hydration",
            "radiator bleeding",
            "loft insulation",
            "rain gear",
        ],
        4 => vec![
            "leather drying",
            "AC filters",
            "spice blends",
            "ferry tides",
        ],
        5 => vec![
            "salmon plank",
            "gutter screens",
            "moss roof",
            "bike fenders",
        ],
        6 => vec!["winter tires", "rye starter", "heat dial", "bike pass"],
        7 => vec![
            "marmalade set",
            "sash cords",
            "cold swimming",
            "rail sleeper",
        ],
        8 => vec![
            "altitude baking",
            "bike torque",
            "sprinkler purge",
            "chile storage",
        ],
        _ => vec![
            "pepper vines",
            "rice soak",
            "brass polish",
            "cardamom drying",
        ],
    }
    .into_iter()
    .map(str::to_owned)
    .collect();
    let ev_word = ambig_ev_words[world_idx];
    let topic = ambig_topics[world_idx];
    let cap_topic = {
        let mut ch = topic.chars();
        match ch.next() {
            None => String::new(),
            Some(c) => c.to_ascii_uppercase().to_string() + ch.as_str(),
        }
    };
    let mut doc_clause_refs = Vec::new();
    doc_clause_refs.push(("dc_lease".to_owned(), "deposit".to_owned()));
    doc_clause_refs.push(("dc_lease".to_owned(), "notice period".to_owned()));
    if let Some(d) = s
        .docs
        .iter()
        .find(|d| d.key == "dc_insurance" || d.key == "dc_policy")
    {
        doc_clause_refs.push((d.key.to_owned(), "renewal".to_owned()));
        doc_clause_refs.push((d.key.to_owned(), "deductible".to_owned()));
    }
    WorldConfig {
        id: s.id.to_owned(),
        me: s.me.to_owned(),
        city: s.city.to_owned(),
        tz: s.tz.to_owned(),
        currency: s.currency.to_owned(),
        currency_sym: s.currency_sym.to_owned(),
        trip_name: s.trip_name.to_owned(),
        cafe_name: s.cafe_name.to_owned(),
        cafe_menu_title: s.cafe_menu_title.to_owned(),
        cafe_menu_body: s.cafe_menu_body.to_owned(),
        cafe_menu_item: s.cafe_menu_item.to_owned(),
        freq_shop: s.freq_shop.to_owned(),
        biggest_shop: s.biggest_shop.to_owned(),
        grocery_shop: s.grocery_shop.to_owned(),
        fuel_shop: s.fuel_shop.to_owned(),
        transit_shop: s.transit_shop.to_owned(),
        utility_shop: s.utility_shop.to_owned(),
        pharmacy_shop: s.pharmacy_shop.to_owned(),
        landlord_shop: s.landlord_shop.to_owned(),
        salary_label: s.salary_label.to_owned(),
        twin_first: s.twin_first.to_owned(),
        twin_a_key: s.twin_a_key.to_owned(),
        twin_b_key: s.twin_b_key.to_owned(),
        extra_category: s.extra_category.to_owned(),
        task_lists: s.task_lists.map(str::to_owned),
        notebooks: s.notebooks.map(str::to_owned),
        folders: s.folders.map(str::to_owned),
        albums: s.albums.map(str::to_owned),
        tags: s.tags.map(str::to_owned),
        people: s
            .people
            .iter()
            .map(|p| PersonConfig {
                key: p.key.to_owned(),
                title: p.title.to_owned(),
                given: p.given.to_owned(),
                family: p.family.to_owned(),
                role: p.role.to_owned(),
                org: p.org.to_owned(),
                phone: p.phone.map(str::to_owned),
                email: p.email.map(str::to_owned),
                handle: p.handle.map(str::to_owned),
                birthday: p.birthday.map(str::to_owned),
                cadence_days: p.cadence_days,
                starred: p.starred,
                trashed: p.trashed,
            })
            .collect(),
        touches: s
            .touches
            .iter()
            .map(|t| TouchConfig {
                person_key: t.person_key.to_owned(),
                kind: t.kind.to_owned(),
                at: t.at.to_owned(),
                notes: t.notes.to_owned(),
            })
            .collect(),
        events: s
            .events
            .iter()
            .map(|e| EventConfig {
                key: e.key.to_owned(),
                title: e.title.to_owned(),
                starts: e.starts.to_owned(),
                ends: e.ends.to_owned(),
                all_day: e.all_day,
                location: e.location.to_owned(),
                rule: e.rule.map(str::to_owned),
                guest_key: e.guest_key.map(str::to_owned),
                work_cal: e.work_cal,
                cancelled: e.cancelled,
                trashed: e.trashed,
            })
            .collect(),
        tasks: s
            .tasks
            .iter()
            .map(|t| TaskConfig {
                key: t.key.to_owned(),
                title: t.title.to_owned(),
                due: t.due.map(str::to_owned),
                list_idx: t.list_idx,
                priority: t.priority,
                rule: t.rule.map(str::to_owned),
                done: t.done,
                starred: t.starred,
                archived: t.archived,
                trashed: t.trashed,
                tag: t.tag.map(str::to_owned),
            })
            .collect(),
        notes: s
            .notes
            .iter()
            .map(|n| NoteConfig {
                key: n.key.to_owned(),
                title: n.title.to_owned(),
                body: n.body.to_owned(),
                notebook_idx: n.notebook_idx,
                journal_on: n.journal_on.map(str::to_owned),
                checklist_items: n.checklist_items.iter().map(|i| (*i).to_owned()).collect(),
                starred: n.starred,
                archived: n.archived,
                trashed: n.trashed,
                tag: n.tag.map(str::to_owned),
            })
            .collect(),
        docs: s
            .docs
            .iter()
            .map(|d| DocConfig {
                key: d.key.to_owned(),
                title: d.title.to_owned(),
                body: d.body.to_owned(),
                folder_idx: d.folder_idx,
                expires_on: d.expires_on.map(str::to_owned),
                starred: d.starred,
                trashed: d.trashed,
                tag: d.tag.map(str::to_owned),
            })
            .collect(),
        places: s
            .places
            .iter()
            .map(|p| PlaceConfig {
                title: p.title.to_owned(),
                lat: p.lat,
                lon: p.lon,
            })
            .collect(),
        photos: s
            .photos
            .iter()
            .map(|p| PhotoConfig {
                title: p.title.to_owned(),
                taken_at: p.taken_at.to_owned(),
                place_idx: p.place_idx,
                album_idx: p.album_idx,
                depicts_key: p.depicts_key.map(str::to_owned),
                starred: p.starred,
                trashed: p.trashed,
            })
            .collect(),
        accounts: [
            AccountConfig {
                title: s.accounts[0].title.to_owned(),
                kind: s.accounts[0].kind.to_owned(),
                opening: s.accounts[0].opening,
            },
            AccountConfig {
                title: s.accounts[1].title.to_owned(),
                kind: s.accounts[1].kind.to_owned(),
                opening: s.accounts[1].opening,
            },
            AccountConfig {
                title: s.accounts[2].title.to_owned(),
                kind: s.accounts[2].kind.to_owned(),
                opening: s.accounts[2].opening,
            },
            AccountConfig {
                title: s.accounts[3].title.to_owned(),
                kind: s.accounts[3].kind.to_owned(),
                opening: s.accounts[3].opening,
            },
        ],
        budgets: s
            .budgets
            .iter()
            .map(|b| BudgetConfig {
                category: b.category.to_owned(),
                amount: b.amount,
                carry: b.carry,
            })
            .collect(),
        workouts: s
            .workouts
            .iter()
            .map(|w| WorkoutConfig {
                kind: w.kind.to_owned(),
                title: w.title.to_owned(),
                starts: w.starts.to_owned(),
                moving_s: w.moving_s,
                distance_m: w.distance_m,
                energy_kcal: w.energy_kcal,
                heart_bpm: w.heart_bpm,
                climb_m: w.climb_m,
            })
            .collect(),
        ambiguous_shop: s.freq_shop.to_owned(),
        ambiguous_event_word: ev_word.to_owned(),
        ambiguous_topic: topic.to_owned(),
        ambiguous_topic_note_title: format!("{cap_topic} maintenance notes"),
        ambiguous_topic_doc_title: format!(
            "{cap_topic} {}",
            [
                "manual",
                "handbook",
                "overview",
                "brief",
                "reference",
                "summary",
                "dossier",
                "primer",
                "notes",
                "outline"
            ][world_idx % 10]
        ),
        ambiguous_topic_task_title: format!("Inspect {cap_topic} part"),
        ambiguous_event_titles: [
            format!("Morning {ev_word} slot"),
            format!("Evening {ev_word} slot"),
        ],
        diary_event_title: diary_titles[world_idx].to_owned(),
        diary_event_starts: "2026-06-14T20:00".to_owned(),
        diary_event_ends: "2026-06-14T20:30".to_owned(),
        trip_day_labels: vec![
            "day 1".to_owned(),
            "day 2".to_owned(),
            "first day".to_owned(),
        ],
        itinerary_doc_key: "dc_itinerary".to_owned(),
        doc_clause_refs,
        one_offs: world_one_offs(world_idx)
            .into_iter()
            .map(|(a, b, c, d, e)| (a.to_owned(), b, c, d, e.map(str::to_owned)))
            .collect(),
        split_merchants: world_split_merchants(world_idx)
            .into_iter()
            .map(|(a, b, c, d, e, f, g, h)| {
                (
                    a.to_owned(),
                    b.to_owned(),
                    c,
                    d,
                    e,
                    f,
                    g.to_owned(),
                    h.to_owned(),
                )
            })
            .collect(),
        organic_notes: world_organic_notes(world_idx)
            .into_iter()
            .map(|(a, b)| (a.to_owned(), b.to_owned()))
            .collect(),
        organic_tasks: world_organic_tasks(world_idx)
            .into_iter()
            .map(str::to_owned)
            .collect(),
        extra_tasks: {
            let (u, sb) = world_extra_tasks(world_idx);
            (u.to_owned(), sb.to_owned())
        },
        unfiled_photo: world_unfiled_photo(world_idx).to_owned(),
        note_verbs: note_verbs[world_idx].map(str::to_owned),
        task_verbs: task_verbs[world_idx].map(str::to_owned),
        topic_nouns: topic_nouns[world_idx].map(str::to_owned),
        chat_distractor_topics: chat_topics,
        is_procedural: false,
    }
}

pub fn seed_world(world_idx: usize) -> Result<SeededWorld, String> {
    let spec = world_config(world_idx);
    let dir = tempfile::tempdir().map_err(|e| format!("tempdir {}: {e}", spec.id))?;
    let vault_path = dir.path().join("vault.db");

    let epoch_ms: i64 = "2026-06-15T09:00:00Z"
        .parse::<jiff::Timestamp>()
        .map_err(|e| e.to_string())?
        .as_millisecond();
    let clock = MutableClock(Arc::new(AtomicI64::new(epoch_ms)));
    let vault_ids = SeededIds::new(format!("datagen:v29:{}", spec.id));
    let vault = Vault::create_with(&vault_path, Box::new(clock.clone()), Box::new(vault_ids))
        .map_err(|e| format!("create vault {}: {e}", spec.id))?;
    vault
        .found_in(&spec.city, &spec.me, &spec.currency)
        .map_err(|e| format!("found vault {}: {e}", spec.id))?;
    vault.close().map_err(|e| e.to_string())?;

    let core_ids = Arc::new(SeededIds::new(format!("datagen:core:{}", spec.id)));
    let config = CoreConfig::new(&vault_path)
        .opening_existing()
        .with_clock(Arc::new(clock.clone()), core_ids);
    let core = Core::open(config).map_err(|e| format!("open core {}: {e}", spec.id))?;
    core.open_own_bytes(dir.path().join("vault.bytes"))
        .map_err(|e| format!("open bytes {}: {e}", spec.id))?;

    let id_gen = SeededIds::new(format!("datagen:ids:{}", spec.id));
    let mut entities = WorldEntities::default();
    let mut cursor_ms = epoch_ms - 86_400_000 * 120;
    let mut seq = 0u64;

    let mut run = |cmd: &str, input: Value| -> Result<Value, String> {
        if cmd.starts_with("locker.") {
            return Err(format!("world {} attempted locker command {cmd}", spec.id));
        }
        cursor_ms += 60_000;
        seq += 1;
        clock.set_ms(cursor_ms);
        let outcome = core
            .command(cmd, &input, &format!("seed:{seq}"))
            .map_err(|e| format!("{} {cmd}: {e}", spec.id))?;
        if outcome.status != CommandStatus::Executed {
            return Err(format!(
                "{} {cmd} refused {input}: {:?}",
                spec.id,
                outcome.detail.or(outcome.reason)
            ));
        }
        Ok(outcome.output)
    };
    let mint = || id_gen.next();

    let cal_personal_id = mint();
    run(
        "container.add",
        json!({"id": cal_personal_id, "kind": "calendar", "title": "Personal", "color": "indigo"}),
    )?;
    let cal_work_id = mint();
    run(
        "container.add",
        json!({"id": cal_work_id, "kind": "calendar", "title": "Work", "color": "raspberry"}),
    )?;

    for title in &spec.task_lists {
        let id = mint();
        run(
            "container.add",
            json!({"id": id, "kind": "task_list", "title": title}),
        )?;
        entities.list_ids.push(ResolvedItem {
            id,
            kind: "task_list".to_owned(),
            title: title.clone(),
        });
    }

    for title in &spec.notebooks {
        let id = mint();
        run(
            "container.add",
            json!({"id": id, "kind": "notebook", "title": title}),
        )?;
        entities.notebook_ids.push(ResolvedItem {
            id,
            kind: "notebook".to_owned(),
            title: title.clone(),
        });
    }

    for title in &spec.folders {
        let id = mint();
        run(
            "container.add",
            json!({"id": id, "kind": "folder", "title": title}),
        )?;
        entities.folder_ids.push(ResolvedItem {
            id,
            kind: "folder".to_owned(),
            title: title.clone(),
        });
    }

    for title in &spec.albums {
        let id = mint();
        run(
            "container.add",
            json!({"id": id, "kind": "album", "title": title}),
        )?;
        entities.album_ids.push(ResolvedItem {
            id,
            kind: "album".to_owned(),
            title: title.clone(),
        });
    }

    for place in &spec.places {
        let id = mint();
        run(
            "place.add",
            json!({"id": id, "title": place.title, "lat": place.lat, "lon": place.lon}),
        )?;
        entities.place_ids.push(ResolvedItem {
            id,
            kind: "place".to_owned(),
            title: place.title.clone(),
        });
    }

    let training = world_indices_for(Split::Train, false).contains(&world_idx);
    for (position, p) in spec.people.iter().enumerate() {
        let id = mint();
        let mut contacts = Vec::new();
        if let Some(phone) = &p.phone {
            contacts.push(json!({"kind": "phone", "label": "mobile", "value": phone}));
        }
        if let Some(email) = &p.email {
            contacts.push(json!({"kind": "email", "label": "work", "value": email}));
        }
        if let Some(handle) = &p.handle {
            contacts.push(json!({"kind": "handle", "label": "social", "value": handle}));
        }
        let mut dates = Vec::new();
        if let Some(bday) = &p.birthday {
            dates.push(json!({"kind": "birthday", "date": bday}));
        }
        let mut payload = json!({
            "id": id,
            "create": true,
            "title": p.title,
            "given": p.given,
            "family": p.family,
            "role": p.role,
            "org": p.org,
            "contacts": contacts,
            "dates": dates,
        });
        if training && !spec.places.is_empty() {
            payload["met"] = json!(spec.places[position % spec.places.len()].title);
        }
        if let Some(cadence) = p.cadence_days {
            payload["cadence_days"] = json!(cadence);
        }
        run("person.save", payload)?;
        if p.starred {
            run("flag.set", json!({"id": id, "flag": "starred"}))?;
        }
        if p.trashed {
            run("entity.trash", json!({"id": id}))?;
        }
        entities.by_key.insert(
            p.key.clone(),
            ResolvedItem {
                id,
                kind: "person".to_owned(),
                title: p.title.clone(),
            },
        );
    }

    for (touch_idx, t) in spec.touches.iter().enumerate() {
        let Some(person) = entities.by_key.get(&t.person_key) else {
            return Err(format!("missing person key {}", t.person_key));
        };
        let ts_ms =
            t.at.parse::<jiff::Timestamp>()
                .map_err(|e| format!("touch.add at {}: {e}", t.at))?
                .as_millisecond();
        clock.set_ms(ts_ms);
        let outcome = core
            .command(
                "touch.add",
                &json!({
                    "people": [person.id],
                    "kind": t.kind,
                    "notes": t.notes,
                }),
                &format!("seed:touch:{touch_idx}"),
            )
            .map_err(|e| format!("{} touch.add: {e}", spec.id))?;
        if outcome.status != CommandStatus::Executed {
            return Err(format!(
                "{} touch.add refused: {:?}",
                spec.id,
                outcome.detail.or(outcome.reason)
            ));
        }
        if let Some(tid) = outcome.output.get("id").and_then(Value::as_str) {
            entities.touch_ids.push((
                ResolvedItem {
                    id: tid.to_owned(),
                    kind: "touch".to_owned(),
                    title: if t.notes.is_empty() {
                        person.title.clone()
                    } else {
                        t.notes.clone()
                    },
                },
                person.title.clone(),
            ));
        }
    }

    let mut attached_place_event = false;
    for ev in &spec.events {
        let id = mint();
        let mut payload = json!({
            "id": id,
            "title": ev.title,
            "timing": if ev.all_day { "all-day" } else { "floating" },
            "starts": ev.starts,
            "ends": ev.ends,
            "calendar_id": if ev.work_cal { &cal_work_id } else { &cal_personal_id },
            "status": "confirmed",
        });
        if !ev.location.is_empty() {
            payload["location"] = json!(ev.location);
        }
        if !attached_place_event && !ev.cancelled && !ev.trashed && !entities.place_ids.is_empty() {
            payload["place_id"] = json!(entities.place_ids[0].id);
            attached_place_event = true;
        }
        if let Some(rule) = &ev.rule {
            payload["rule"] = json!(rule);
        }
        if let Some(gkey) = &ev.guest_key
            && let Some(guest) = entities.by_key.get(gkey)
        {
            let self_id = core
                .with_vault(|v| {
                    Ok(v.read(|conn| {
                        let res = centraid_domain::read::door::run_on(
                            conn,
                            &centraid_domain::apps::entity::VAULT_INFO,
                            &centraid_domain::read::Args::new(),
                        )
                        .map(|ans| {
                            ans.rows
                                .into_iter()
                                .next()
                                .map(|info| info.self_id)
                                .filter(|s| !s.is_empty())
                        })
                        .map_err(|e| e.to_string());
                        Ok(res)
                    })?)
                })
                .ok()
                .and_then(|r| r.ok())
                .flatten();
            if let Some(self_id) = self_id {
                payload["guests"] = json!([{"person_id": guest.id}, {"person_id": self_id}]);
            } else {
                payload["guests"] = json!([{"person_id": guest.id}]);
            }
        }
        run("event.add", payload)?;
        if ev.cancelled {
            run("event.cancel", json!({"id": id}))?;
        }
        if ev.trashed {
            run("entity.trash", json!({"id": id}))?;
        }
        entities.by_key.insert(
            ev.key.clone(),
            ResolvedItem {
                id,
                kind: "event".to_owned(),
                title: ev.title.clone(),
            },
        );
    }

    if !spec.is_procedural {
        for (idx, title) in spec.ambiguous_event_titles.iter().enumerate() {
            let id = mint();
            let day = 19 + idx;
            run(
                "event.add",
                json!({
                    "id": id,
                    "title": title,
                    "timing": "floating",
                    "starts": format!("2026-06-{day:02}T11:00"),
                    "ends": format!("2026-06-{day:02}T11:30"),
                    "calendar_id": &cal_work_id,
                    "status": "confirmed",
                }),
            )?;
            entities.by_key.insert(
                format!("ev_ambig_{}", idx + 1),
                ResolvedItem {
                    id,
                    kind: "event".to_owned(),
                    title: title.clone(),
                },
            );
        }
    }

    let diary_ev_id = mint();
    run(
        "event.add",
        json!({
            "id": diary_ev_id,
            "title": spec.diary_event_title,
            "timing": "floating",
            "starts": spec.diary_event_starts,
            "ends": spec.diary_event_ends,
            "calendar_id": &cal_personal_id,
            "status": "confirmed",
        }),
    )?;
    entities.by_key.insert(
        "ev_diary_distractor".to_owned(),
        ResolvedItem {
            id: diary_ev_id,
            kind: "event".to_owned(),
            title: spec.diary_event_title.clone(),
        },
    );

    let mut first_open_task: Option<ResolvedItem> = None;
    for task in &spec.tasks {
        let id = mint();
        let mut payload = json!({
            "id": id,
            "title": task.title,
            "parent_id": entities.list_ids[task.list_idx % entities.list_ids.len()].id,
        });
        if let Some(due) = &task.due {
            payload["due"] = json!(due);
        }
        if let Some(priority) = task.priority {
            payload["priority"] = json!(priority);
        }
        if let Some(rule) = &task.rule {
            payload["rule"] = json!(rule);
        }
        run("task.add", payload)?;
        if task.done {
            run("task.complete", json!({"id": id}))?;
        }
        if task.starred {
            run("flag.set", json!({"id": id, "flag": "starred"}))?;
        }
        if task.archived {
            run("flag.set", json!({"id": id, "flag": "archived"}))?;
        }
        if let Some(tag) = &task.tag {
            run("tag.add", json!({"id": id, "label": tag}))?;
        }
        if task.trashed {
            run("entity.trash", json!({"id": id}))?;
        }
        let item = ResolvedItem {
            id,
            kind: "task".to_owned(),
            title: task.title.clone(),
        };
        if first_open_task.is_none() && !task.done && !task.trashed {
            first_open_task = Some(item.clone());
        }
        entities.by_key.insert(task.key.clone(), item);
    }

    let (undated_title, subtask_title) = (&spec.extra_tasks.0, &spec.extra_tasks.1);
    let undated_id = mint();
    run(
        "task.add",
        json!({
            "id": undated_id,
            "title": undated_title,
            "parent_id": entities.list_ids[0].id,
        }),
    )?;
    entities.bg_task_ids.push(ResolvedItem {
        id: undated_id,
        kind: "task".to_owned(),
        title: undated_title.clone(),
    });
    if let Some(parent_tk) = first_open_task {
        let sub_id = mint();
        run(
            "task.add",
            json!({
                "id": sub_id,
                "title": subtask_title,
                "parent_id": parent_tk.id,
            }),
        )?;
        entities.subtask_parents.push(parent_tk);
    }

    let ambig_tk_id = mint();
    run(
        "task.add",
        json!({
            "id": ambig_tk_id,
            "title": spec.ambiguous_topic_task_title,
            "parent_id": entities.list_ids[0].id,
        }),
    )?;
    entities.bg_task_ids.push(ResolvedItem {
        id: ambig_tk_id,
        kind: "task".to_owned(),
        title: spec.ambiguous_topic_task_title.clone(),
    });

    for note in &spec.notes {
        let id = mint();
        let mut payload = json!({
            "id": id,
            "title": note.title,
            "body": note.body,
            "format": "markdown",
            "notebook_id": entities.notebook_ids[note.notebook_idx % entities.notebook_ids.len()].id,
        });
        if let Some(j) = &note.journal_on {
            payload["journal_on"] = json!(j);
        }
        run("note.add", payload)?;
        if note.starred {
            run("flag.set", json!({"id": id, "flag": "starred"}))?;
        }
        if note.archived {
            run("flag.set", json!({"id": id, "flag": "archived"}))?;
        }
        if let Some(tag) = &note.tag {
            run("tag.add", json!({"id": id, "label": tag}))?;
        }
        if note.trashed {
            run("entity.trash", json!({"id": id}))?;
        }
        entities.by_key.insert(
            note.key.clone(),
            ResolvedItem {
                id,
                kind: "note".to_owned(),
                title: note.title.clone(),
            },
        );
    }

    let ambig_nt_id = mint();
    run(
        "note.add",
        json!({
            "id": ambig_nt_id,
            "title": spec.ambiguous_topic_note_title,
            "body": format!("Notes regarding {} setup and upkeep in {}.", spec.ambiguous_topic, spec.city),
            "format": "markdown",
            "notebook_id": entities.notebook_ids[0].id,
        }),
    )?;
    entities.bg_note_ids.push(ResolvedItem {
        id: ambig_nt_id,
        kind: "note".to_owned(),
        title: spec.ambiguous_topic_note_title.clone(),
    });

    let menu_id = mint();
    run(
        "document.add",
        json!({
            "id": menu_id,
            "title": spec.cafe_menu_title,
            "media_type": "text/plain",
            "body_text": spec.cafe_menu_body,
            "folder_id": entities.folder_ids[3].id,
        }),
    )?;
    entities.by_key.insert(
        "cafe_menu".to_owned(),
        ResolvedItem {
            id: menu_id,
            kind: "document".to_owned(),
            title: spec.cafe_menu_title.clone(),
        },
    );

    for doc in &spec.docs {
        let id = mint();
        run(
            "document.add",
            json!({
                "id": id,
                "title": doc.title,
                "media_type": "text/markdown",
                "body_text": doc.body,
                "folder_id": entities.folder_ids[doc.folder_idx % entities.folder_ids.len()].id,
            }),
        )?;
        if let Some(exp) = &doc.expires_on {
            run("document.edit", json!({"id": id, "expires_on": exp}))?;
        }
        if doc.starred {
            run("flag.set", json!({"id": id, "flag": "starred"}))?;
        }
        if let Some(tag) = &doc.tag {
            run("tag.add", json!({"id": id, "label": tag}))?;
        }
        if doc.trashed {
            run("entity.trash", json!({"id": id}))?;
        }
        entities.by_key.insert(
            doc.key.clone(),
            ResolvedItem {
                id,
                kind: "document".to_owned(),
                title: doc.title.clone(),
            },
        );
    }

    let ambig_dc_id = mint();
    run(
        "document.add",
        json!({
            "id": ambig_dc_id,
            "title": spec.ambiguous_topic_doc_title,
            "media_type": "text/markdown",
            "body_text": format!("Reference guide covering {} checks and details.", spec.ambiguous_topic),
            "folder_id": entities.folder_ids[0].id,
        }),
    )?;
    entities.by_key.insert(
        "dc_ambig_topic".to_owned(),
        ResolvedItem {
            id: ambig_dc_id,
            kind: "document".to_owned(),
            title: spec.ambiguous_topic_doc_title.clone(),
        },
    );

    let bytes_door = core
        .bytes()
        .ok_or_else(|| format!("{} missing bytes door", spec.id))?;
    for (idx, photo) in spec.photos.iter().enumerate() {
        let id = mint();
        let stub = format!("{}:photo:{idx}:{}", spec.id, photo.title);
        let hash = bytes_door
            .put(stub.as_bytes())
            .map_err(|e| format!("{} photo bytes: {e}", spec.id))?;
        let mut payload = json!({
            "id": id,
            "title": photo.title,
            "taken_at": photo.taken_at,
            "form": "photo",
            "blob": hash,
            "media_type": "image/jpeg",
            "size": stub.len(),
            "width": 1280,
            "height": 960,
        });
        if let Some(pidx) = photo.place_idx {
            let p = &spec.places[pidx % spec.places.len()];
            payload["place_id"] = json!(entities.place_ids[pidx % entities.place_ids.len()].id);
            payload["lat"] = json!(p.lat);
            payload["lon"] = json!(p.lon);
        }
        run("photo.add", payload)?;
        if let Some(aidx) = photo.album_idx {
            run(
                "edge.add",
                json!({
                    "from": entities.album_ids[aidx % entities.album_ids.len()].id,
                    "rel": "contains",
                    "to": id,
                }),
            )?;
        }
        if let Some(pkey) = &photo.depicts_key
            && let Some(person) = entities.by_key.get(pkey)
        {
            run(
                "edge.add",
                json!({"from": id, "rel": "depicts", "to": person.id}),
            )?;
        }
        if photo.starred {
            run("flag.set", json!({"id": id, "flag": "starred"}))?;
        }
        if photo.trashed {
            run("entity.trash", json!({"id": id}))?;
        }
        entities.photo_ids.push(ResolvedItem {
            id,
            kind: "photo".to_owned(),
            title: photo.title.clone(),
        });
    }

    let unfiled_title = &spec.unfiled_photo;
    let unfiled_id = mint();
    let unfiled_stub = format!("{}:photo:unfiled:{unfiled_title}", spec.id);
    let unfiled_hash = bytes_door
        .put(unfiled_stub.as_bytes())
        .map_err(|e| format!("{} unfiled photo bytes: {e}", spec.id))?;
    run(
        "photo.add",
        json!({
            "id": unfiled_id,
            "title": unfiled_title,
            "taken_at": "2026-06-15T10:15:00Z",
            "form": "photo",
            "blob": unfiled_hash,
            "media_type": "image/jpeg",
            "size": unfiled_stub.len(),
            "width": 1280,
            "height": 960,
        }),
    )?;
    entities.photo_ids.push(ResolvedItem {
        id: unfiled_id,
        kind: "photo".to_owned(),
        title: unfiled_title.clone(),
    });

    for acct in &spec.accounts {
        let id = mint();
        run(
            "account.add",
            json!({
                "id": id,
                "title": acct.title,
                "type": acct.kind,
                "currency": spec.currency,
                "opening": acct.opening,
                "opening_on": "2025-01-01",
                "on_budget": acct.kind != "savings",
            }),
        )?;
        entities.account_ids.push(ResolvedItem {
            id,
            kind: "account".to_owned(),
            title: acct.title.clone(),
        });
    }

    let check_id = entities.account_ids[1].id.clone();
    let card_id = entities.account_ids[2].id.clone();
    let cash_id = entities.account_ids[0].id.clone();
    let savings_id = entities.account_ids[3].id.clone();
    let is_inr = spec.currency == "INR";
    let amount = |inr_rs: i64, west_cents: i64| {
        if is_inr {
            inr_rs.to_string()
        } else {
            money::decimal(west_cents, &spec.currency)
        }
    };

    let months = [
        "2025-06", "2025-09", "2025-11", "2025-12", "2026-01", "2026-02", "2026-05", "2026-06",
        "2026-11", "2026-12", "2027-01",
    ];
    for (m_idx, ym) in months.iter().enumerate() {
        let salary_id = mint();
        run(
            "transaction.add",
            json!({
                "id": salary_id,
                "account_id": check_id,
                "amount": amount(145000, 420000),
                "flow": "in",
                "posted_on": format!("{ym}-01"),
                "title": spec.salary_label,
                "category_id": "category:income.pay",
            }),
        )?;
        let rent_id = mint();
        run(
            "transaction.add",
            json!({
                "id": rent_id,
                "account_id": check_id,
                "amount": amount(52000, 145000),
                "flow": "out",
                "posted_on": format!("{ym}-02"),
                "title": spec.landlord_shop,
                "category_id": "category:housing.rent",
            }),
        )?;
        let g_id = mint();
        run(
            "transaction.add",
            json!({
                "id": g_id,
                "account_id": card_id,
                "amount": amount(7200 + (m_idx as i64 % 3) * 850, 13800 + (m_idx as i64 % 3) * 1400),
                "flow": "out",
                "posted_on": format!("{ym}-06"),
                "title": spec.grocery_shop,
                "category_id": "category:food.groceries",
            }),
        )?;
        entities.txn_ids.push(ResolvedItem {
            id: g_id,
            kind: "transaction".to_owned(),
            title: spec.grocery_shop.to_owned(),
        });
        let cafe_id = mint();
        run(
            "transaction.add",
            json!({
                "id": cafe_id,
                "account_id": card_id,
                "amount": amount(890 + (m_idx as i64 % 4) * 160, 2400 + (m_idx as i64 % 4) * 350),
                "flow": "out",
                "posted_on": format!("{ym}-09"),
                "title": spec.cafe_name,
                "category_id": "category:food.dining",
                "memo": "lunch catch-up",
            }),
        )?;
        entities.txn_ids.push(ResolvedItem {
            id: cafe_id,
            kind: "transaction".to_owned(),
            title: spec.cafe_name.to_owned(),
        });
        let freq_day = 3 + (m_idx % 2) * 2;
        for rep in 0..3 {
            let f_id = mint();
            run(
                "transaction.add",
                json!({
                    "id": f_id,
                    "account_id": if rep == 0 { &cash_id } else { &card_id },
                    "amount": amount(210 + rep as i64 * 45, 520 + rep as i64 * 80),
                    "flow": "out",
                    "posted_on": format!("{ym}-{:02}", freq_day + rep * 8),
                    "title": spec.freq_shop,
                    "category_id": "category:food.dining",
                }),
            )?;
            entities.txn_ids.push(ResolvedItem {
                id: f_id,
                kind: "transaction".to_owned(),
                title: spec.freq_shop.to_owned(),
            });
        }
        if m_idx % 2 == 0 {
            let big_id = mint();
            run(
                "transaction.add",
                json!({
                    "id": big_id,
                    "account_id": card_id,
                    "amount": amount(18500, 31500),
                    "flow": "out",
                    "posted_on": format!("{ym}-14"),
                    "title": spec.biggest_shop,
                    "category_id": "category:shopping.general",
                }),
            )?;
            entities.txn_ids.push(ResolvedItem {
                id: big_id,
                kind: "transaction".to_owned(),
                title: spec.biggest_shop.to_owned(),
            });
        }
        let util_id = mint();
        run(
            "transaction.add",
            json!({
                "id": util_id,
                "account_id": check_id,
                "amount": amount(3100 + (m_idx as i64 % 3) * 240, 12800 + (m_idx as i64 % 3) * 1100),
                "flow": "out",
                "posted_on": format!("{ym}-12"),
                "title": spec.utility_shop,
                "category_id": "category:utilities.bills",
            }),
        )?;
        let fuel_id = mint();
        run(
            "transaction.add",
            json!({
                "id": fuel_id,
                "account_id": card_id,
                "amount": amount(2600 + (m_idx as i64 % 2) * 350, 5800 + (m_idx as i64 % 2) * 650),
                "flow": "out",
                "posted_on": format!("{ym}-17"),
                "title": spec.fuel_shop,
                "category_id": "category:transport.fuel",
            }),
        )?;
        let tr_id = mint();
        run(
            "transaction.add",
            json!({
                "id": tr_id,
                "account_id": cash_id,
                "amount": amount(850, 3200),
                "flow": "out",
                "posted_on": format!("{ym}-19"),
                "title": spec.transit_shop,
                "category_id": "category:transport.transit",
            }),
        )?;
        if m_idx % 3 == 0 {
            let ph_id = mint();
            run(
                "transaction.add",
                json!({
                    "id": ph_id,
                    "account_id": card_id,
                    "amount": amount(1380, 4200),
                    "flow": "out",
                    "posted_on": format!("{ym}-22"),
                    "title": spec.pharmacy_shop,
                }),
            )?;
            entities.uncat_txn_ids.push(ResolvedItem {
                id: ph_id,
                kind: "transaction".to_owned(),
                title: spec.pharmacy_shop.to_owned(),
            });
        }
        if m_idx == 4 || m_idx == 7 || m_idx == 9 {
            let out_id = mint();
            let in_id = mint();
            let out_xfer_title = format!("To {} {ym}", spec.accounts[3].title);
            let in_xfer_title = format!("From {} {ym}", spec.accounts[1].title);
            run(
                "transaction.add",
                json!({
                    "id": out_id,
                    "account_id": check_id,
                    "amount": amount(20000, 60000),
                    "flow": "out",
                    "posted_on": format!("{ym}-25"),
                    "title": out_xfer_title,
                }),
            )?;
            run(
                "transaction.add",
                json!({
                    "id": in_id,
                    "account_id": savings_id,
                    "amount": amount(20000, 60000),
                    "flow": "in",
                    "posted_on": format!("{ym}-25"),
                    "title": in_xfer_title,
                }),
            )?;
            run(
                "transaction.link_transfer",
                json!({"id": out_id, "other_id": in_id}),
            )?;
            entities.linked_transfers.push(ResolvedItem {
                id: out_id,
                kind: "transaction".to_owned(),
                title: out_xfer_title,
            });
        }
        if m_idx == 2 || m_idx == 5 {
            let out_id = mint();
            let in_id = mint();
            let out_title = format!("{} sweep {ym}", spec.accounts[1].title);
            let in_title = format!("{} deposit {ym}", spec.accounts[3].title);
            run(
                "transaction.add",
                json!({
                    "id": out_id,
                    "account_id": check_id,
                    "amount": amount(15000, 45000),
                    "flow": "out",
                    "posted_on": format!("{ym}-24"),
                    "title": out_title,
                }),
            )?;
            run(
                "transaction.add",
                json!({
                    "id": in_id,
                    "account_id": savings_id,
                    "amount": amount(15000, 45000),
                    "flow": "in",
                    "posted_on": format!("{ym}-24"),
                    "title": in_title,
                }),
            )?;
            entities.unlinked_transfers.push((
                ResolvedItem {
                    id: out_id,
                    kind: "transaction".to_owned(),
                    title: out_title,
                },
                ResolvedItem {
                    id: in_id,
                    kind: "transaction".to_owned(),
                    title: in_title,
                },
            ));
        }
        for b in &spec.budgets {
            run(
                "budget.set",
                json!({
                    "month": ym,
                    "category_id": b.category,
                    "amount": b.amount,
                    "carry": b.carry,
                }),
            )?;
        }
    }

    if spec.is_procedural {
        for (a_idx, (day, inr_rs, west_cents)) in
            [(4u32, 340i64, 1450i64), (11, 520, 2180), (18, 290, 1120)]
                .into_iter()
                .enumerate()
        {
            let aid = mint();
            let posted_on = format!("2026-06-{day:02}");
            run(
                "transaction.add",
                json!({
                    "id": aid,
                    "account_id": if a_idx == 0 { &cash_id } else { &card_id },
                    "amount": amount(inr_rs, west_cents),
                    "flow": "out",
                    "posted_on": posted_on,
                    "title": spec.ambiguous_shop,
                    "category_id": "category:food.dining",
                }),
            )?;
            entities.txn_ids.push(ResolvedItem {
                id: aid,
                kind: "transaction".to_owned(),
                title: spec.ambiguous_shop.clone(),
            });
        }
    }

    let extra_cat_id = mint();
    run(
        "category.add",
        json!({"id": extra_cat_id, "title": spec.extra_category}),
    )?;
    entities.custom_cat_ids.push(ResolvedItem {
        id: extra_cat_id,
        kind: "category".to_owned(),
        title: spec.extra_category.clone(),
    });

    let live_cats: BTreeMap<String, String> = core
        .with_vault(|v| {
            Ok(v.read(|conn| {
                let res = centraid_domain::read::door::run_on(
                    conn,
                    &centraid_domain::apps::money::CATEGORIES,
                    &centraid_domain::read::Args::new(),
                )
                .map(|ans| ans.rows.into_iter().map(|c| (c.id, c.title)).collect())
                .map_err(|e| e.to_string());
                Ok(res)
            })?)
        })
        .map_err(|e| format!("{} read categories: {e}", spec.id))?
        .map_err(|e| format!("{} read categories: {e}", spec.id))?;
    let cat_title = |key: &str| -> String {
        live_cats
            .get(key)
            .cloned()
            .unwrap_or_else(|| key.rsplit('.').next().unwrap_or(key).to_owned())
    };

    for (rule_idx, (pattern, cat_id)) in [
        (spec.grocery_shop.as_str(), "category:food.groceries"),
        (spec.cafe_name.as_str(), "category:food.dining"),
        (spec.utility_shop.as_str(), "category:utilities.bills"),
    ]
    .into_iter()
    .enumerate()
    {
        let out = run(
            "rule.add",
            json!({
                "match_mode": "contains",
                "match_text": pattern,
                "category_id": cat_id,
                "display_name": pattern,
                "position": (rule_idx + 1) as f64,
            }),
        )?;
        if let Some(rid) = out.get("id").and_then(Value::as_str) {
            entities.rule_ids.push(ResolvedItem {
                id: rid.to_owned(),
                kind: "rule".to_owned(),
                title: pattern.to_owned(),
            });
        }
    }

    for (o_idx, (title, day_off, inr_rs, west_cents, cat)) in spec.one_offs.iter().enumerate() {
        let oid = mint();
        let posted_on = format!("2026-06-{:02}", 3 + day_off);
        let mut payload = json!({
            "id": oid,
            "account_id": card_id,
            "amount": amount(*inr_rs, *west_cents),
            "flow": "out",
            "posted_on": posted_on,
            "title": title,
        });
        if let Some(c) = cat {
            payload["category_id"] = json!(c);
        }
        run("transaction.add", payload)?;
        entities.unique_txn_ids.push(ResolvedItem {
            id: oid,
            kind: "transaction".to_owned(),
            title: title.clone(),
        });
        let _ = o_idx;
    }

    for (s_idx, (title, posted_on, inr_total, inr_a, west_total, west_a, cat_a, cat_b)) in
        spec.split_merchants.iter().enumerate()
    {
        let sid = mint();
        run(
            "transaction.add",
            json!({
                "id": sid,
                "account_id": card_id,
                "amount": amount(*inr_total, *west_total),
                "flow": "out",
                "posted_on": posted_on,
                "title": title,
            }),
        )?;
        let amt1 = amount(*inr_a, *west_a);
        let amt2 = amount(inr_total - inr_a, west_total - west_a);
        let item = ResolvedItem {
            id: sid,
            kind: "transaction".to_owned(),
            title: title.clone(),
        };
        entities.split_txns.push(SplitTxnSeed {
            item: item.clone(),
            cat1_title: cat_title(cat_a),
            amt1,
            cat2_title: cat_title(cat_b),
            amt2,
        });
        let _ = s_idx;
        entities.txn_ids.push(item);
    }

    for w in &spec.workouts {
        let id = mint();
        run(
            "workout.add",
            json!({
                "id": id,
                "type": w.kind,
                "title": w.title,
                "starts": w.starts,
                "moving_s": w.moving_s,
                "distance_m": w.distance_m,
                "energy_kcal": w.energy_kcal,
                "heart_bpm": w.heart_bpm,
                "climb_m": w.climb_m,
            }),
        )?;
        entities.workout_ids.push(ResolvedItem {
            id,
            kind: "workout".to_owned(),
            title: w.title.clone(),
        });
    }

    let fig_starts = [
        Date::new(2025, 12, 20).map_err(|e| e.to_string())?,
        Date::new(2026, 6, 1).map_err(|e| e.to_string())?,
        Date::new(2026, 12, 18).map_err(|e| e.to_string())?,
    ];
    for base in fig_starts {
        for offset in 0_i64..20 {
            let day = base
                .checked_add(jiff::Span::new().days(offset))
                .map_err(|e| e.to_string())?
                .to_string();
            let steps = 6400 + ((offset * 733) % 5800);
            let sleep_min = 385 + ((offset * 29) % 95);
            let kcal = 390 + ((offset * 47) % 240);
            let exercise = 22 + ((offset * 11) % 38);
            let rhr = 55 + ((offset * 3) % 9);
            for (metric, value) in [
                ("steps", json!(steps)),
                ("sleep_min", json!(sleep_min)),
                ("active_energy_kcal", json!(kcal)),
                ("exercise_min", json!(exercise)),
                ("resting_hr_bpm", json!(rhr)),
            ] {
                run(
                    "measurement.add",
                    json!({"day": day, "metric": metric, "value": value}),
                )?;
            }
            if offset % 5 == 0 {
                let wt = 68.5 + (offset as f64 * 0.1);
                run(
                    "reading.add",
                    json!({"metric": "weight_kg", "at": format!("{day}T08:00:00.000Z"), "value": wt}),
                )?;
            }
        }
    }

    for (idx, (title, body)) in spec.organic_notes.iter().enumerate() {
        let id = mint();
        let nb_id = &entities.notebook_ids[(idx + world_idx) % entities.notebook_ids.len()].id;
        run(
            "note.add",
            json!({"id": id, "title": title, "body": body, "format": "markdown", "notebook_id": nb_id}),
        )?;
        entities.bg_note_ids.push(ResolvedItem {
            id,
            kind: "note".to_owned(),
            title: title.clone(),
        });
    }

    for (idx, title) in spec.organic_tasks.iter().enumerate() {
        let id = mint();
        let ls_id = &entities.list_ids[(idx + world_idx) % entities.list_ids.len()].id;
        run(
            "task.add",
            json!({"id": id, "title": title, "parent_id": ls_id}),
        )?;
        entities.bg_task_ids.push(ResolvedItem {
            id,
            kind: "task".to_owned(),
            title: title.clone(),
        });
    }

    let non_twins: Vec<_> = spec
        .people
        .iter()
        .filter(|p| !p.trashed && !p.title.starts_with(&spec.twin_first))
        .collect();
    let nv = &spec.note_verbs;
    let tv = &spec.task_verbs;
    let tn = &spec.topic_nouns;
    for (pi, p) in non_twins.iter().enumerate() {
        let nb_id = &entities.notebook_ids[(pi + world_idx) % entities.notebook_ids.len()].id;
        let ls_id = &entities.list_ids[(pi + world_idx) % entities.list_ids.len()].id;
        for k in 0..1 {
            let n_idx = pi * 3 + k;
            let n_title = format!(
                "{} {} {}",
                p.given,
                tn[n_idx % 4],
                nv[(n_idx / 4 + n_idx) % 4]
            );
            let n_body = format!("{} ({}).", p.title, p.org);
            let nid = mint();
            run(
                "note.add",
                json!({"id": nid, "title": n_title, "body": n_body, "format": "markdown", "notebook_id": nb_id}),
            )?;
            if k == 0
                && let Some(person) = entities.by_key.get(&p.key)
            {
                run(
                    "edge.add",
                    json!({"from": nid, "rel": "about", "to": person.id}),
                )?;
            }
            entities.bg_note_ids.push(ResolvedItem {
                id: nid,
                kind: "note".to_owned(),
                title: n_title,
            });
            let t_title = format!(
                "{} {} {}",
                tv[(pi + k * 2) % 4],
                p.given,
                tn[(pi + k + 1) % 4]
            );
            let tid = mint();
            run(
                "task.add",
                json!({"id": tid, "title": t_title, "parent_id": ls_id}),
            )?;
            if k == 0
                && let Some(person) = entities.by_key.get(&p.key)
            {
                run(
                    "edge.add",
                    json!({"from": tid, "rel": "about", "to": person.id}),
                )?;
            }
            entities.bg_task_ids.push(ResolvedItem {
                id: tid,
                kind: "task".to_owned(),
                title: t_title,
            });
        }
    }

    let extra_refs: Vec<(String, String)> = vec![
        (
            format!("{} {}", spec.task_lists[0], nv[0]),
            format!("Upkeep checkpoints tied to {}.", spec.task_lists[0]),
        ),
        (
            format!("{} {}", spec.folders[1], nv[1]),
            format!("Renewal schedule alongside {}.", spec.folders[1]),
        ),
        (
            format!("{} {}", spec.albums[0], nv[2]),
            format!("Captions drafted for {} shots.", spec.albums[0]),
        ),
    ];
    for (ei, (etitle, ebody)) in extra_refs.into_iter().enumerate() {
        let nid = mint();
        let nb_id = &entities.notebook_ids[(ei + world_idx) % entities.notebook_ids.len()].id;
        run(
            "note.add",
            json!({"id": nid, "title": etitle, "body": ebody, "format": "markdown", "notebook_id": nb_id}),
        )?;
        entities.bg_note_ids.push(ResolvedItem {
            id: nid,
            kind: "note".to_owned(),
            title: etitle,
        });
    }

    clock.set_ms(epoch_ms);
    let door = core.assist_door();

    Ok(SeededWorld {
        _dir: dir,
        spec,
        clock,
        core,
        door,
        entities,
    })
}

fn world_one_offs(world_idx: usize) -> [(&'static str, u32, i64, i64, Option<&'static str>); 6] {
    match world_idx {
        0 => [
            (
                "Blossom Book House",
                0,
                740,
                2900,
                Some("category:shopping.general"),
            ),
            (
                "Indiranagar Dental Spa",
                1,
                2400,
                9600,
                Some("category:health"),
            ),
            ("CMH Road Cobbler", 2, 420, 1800, None),
            ("Lavelle Florals", 4, 980, 3600, None),
            (
                "Glen's Bakehouse",
                5,
                390,
                1600,
                Some("category:food.dining"),
            ),
            ("Koramangala Hardware", 7, 1320, 4800, None),
        ],
        1 => [
            (
                "BookPeople Lamar",
                0,
                700,
                2850,
                Some("category:shopping.general"),
            ),
            (
                "Barton Creek Dental",
                1,
                2100,
                9800,
                Some("category:health"),
            ),
            ("South First Shoe Repair", 2, 450, 2100, None),
            ("Eastside Blooms", 4, 900, 3400, None),
            (
                "Swedish Hill Bakery",
                5,
                350,
                1550,
                Some("category:food.dining"),
            ),
            ("Breed & Co Hardware", 7, 1280, 4700, None),
        ],
        2 => [
            (
                "Hodges Figgis",
                0,
                680,
                2750,
                Some("category:shopping.general"),
            ),
            (
                "Merrion Square Dental",
                1,
                2300,
                9200,
                Some("category:health"),
            ),
            ("Grafton Bootmaker", 2, 480, 2000, None),
            ("Ranelagh Flower Studio", 4, 920, 3300, None),
            ("Bretzel Bakery", 5, 310, 1350, Some("category:food.dining")),
            ("Phibsboro Ironmongers", 7, 1180, 4400, None),
        ],
        3 => [
            (
                "Afflecks Vinyl",
                0,
                650,
                2600,
                Some("category:shopping.general"),
            ),
            (
                "Didsbury Dental Care",
                1,
                2050,
                8800,
                Some("category:health"),
            ),
            ("Northern Quarter Cobbler", 2, 410, 1750, None),
            ("Ancoats Botanicals", 4, 870, 3100, None),
            ("Pollen Bakery", 5, 330, 1400, Some("category:food.dining")),
            ("Chorlton DIY Supply", 7, 1220, 4500, None),
        ],
        4 => [
            (
                "Kitab Khana Fort",
                0,
                790,
                3000,
                Some("category:shopping.general"),
            ),
            ("Pali Hill Dental", 1, 2600, 9900, Some("category:health")),
            ("Bandra Leather Works", 2, 520, 2200, None),
            ("Colaba Orchid House", 4, 1040, 3700, None),
            (
                "Mag St Bread Co",
                5,
                440,
                1750,
                Some("category:food.dining"),
            ),
            ("Linking Road Electricals", 7, 1410, 4900, None),
        ],
        5 => [
            (
                "Elliott Bay Books",
                0,
                720,
                2950,
                Some("category:shopping.general"),
            ),
            (
                "Fremont Smile Studio",
                1,
                2250,
                10200,
                Some("category:health"),
            ),
            ("Ballard Heel Bar", 2, 460, 1950, None),
            ("Pike Place Bouquets", 4, 940, 3500, None),
            (
                "Sea Wolf Bakers",
                5,
                360,
                1500,
                Some("category:food.dining"),
            ),
            ("Stone Way Hardware", 7, 1340, 4850, None),
        ],
        6 => [
            (
                "Dussmann Kultur",
                0,
                690,
                2800,
                Some("category:shopping.general"),
            ),
            ("Kreuzberg Zahnarzt", 1, 2150, 9100, Some("category:health")),
            ("Schuhmacherei Oranien", 2, 430, 1850, None),
            ("Blumenladen Mitte", 4, 880, 3200, None),
            ("Zeit fur Brot", 5, 320, 1300, Some("category:food.dining")),
            ("Bauhaus Depot", 7, 1260, 4650, None),
        ],
        7 => [
            (
                "Topping & Company",
                0,
                670,
                2700,
                Some("category:shopping.general"),
            ),
            ("Bruntsfield Dental", 1, 2100, 8900, Some("category:health")),
            ("Morningside Cobbler", 2, 400, 1700, None),
            ("Stockbridge Stems", 4, 860, 3050, None),
            (
                "Twelve Triangles",
                5,
                300,
                1250,
                Some("category:food.dining"),
            ),
            ("Marchmont Hardware", 7, 1200, 4350, None),
        ],
        8 => [
            (
                "Tattered Cover LoDo",
                0,
                710,
                2900,
                Some("category:shopping.general"),
            ),
            (
                "Cherry Creek Dental",
                1,
                2200,
                9700,
                Some("category:health"),
            ),
            ("Wash Park Shoe Shop", 2, 440, 1900, None),
            ("Platte Florist", 4, 910, 3350, None),
            ("Bakery Four", 5, 340, 1450, Some("category:food.dining")),
            ("Ace Broadway Supply", 7, 1290, 4750, None),
        ],
        _ => [
            (
                "Fort Kochi Books",
                0,
                640,
                2500,
                Some("category:shopping.general"),
            ),
            ("Kochi Smile Clinic", 1, 1950, 8400, Some("category:health")),
            ("Broadway Tailors", 2, 380, 1600, None),
            ("Marine Drive Florist", 4, 820, 2950, None),
            (
                "Kashi Art Bakery",
                5,
                290,
                1200,
                Some("category:food.dining"),
            ),
            ("Ernakulam Tools", 7, 1150, 4200, None),
        ],
    }
}

#[allow(clippy::type_complexity)]
fn world_split_merchants(
    world_idx: usize,
) -> [(
    &'static str,
    &'static str,
    i64,
    i64,
    i64,
    i64,
    &'static str,
    &'static str,
); 3] {
    match world_idx {
        0 => [
            (
                "Reliance Smart",
                "2026-06-11",
                600,
                400,
                6000,
                4000,
                "category:food.groceries",
                "category:food.dining",
            ),
            (
                "Star Bazaar",
                "2026-06-08",
                1000,
                650,
                10000,
                6500,
                "category:shopping.general",
                "category:food.groceries",
            ),
            (
                "BigBasket Order",
                "2026-05-21",
                850,
                500,
                8500,
                5000,
                "category:food.groceries",
                "category:utilities.bills",
            ),
        ],
        1 => [
            (
                "Central Market",
                "2026-06-11",
                600,
                400,
                6000,
                4000,
                "category:food.groceries",
                "category:food.dining",
            ),
            (
                "Target Mueller",
                "2026-06-08",
                1000,
                650,
                10000,
                6500,
                "category:shopping.general",
                "category:food.groceries",
            ),
            (
                "Whole Foods Lamar",
                "2026-05-21",
                850,
                500,
                8500,
                5000,
                "category:food.groceries",
                "category:health",
            ),
        ],
        2 => [
            (
                "Dunnes Superstore",
                "2026-06-11",
                600,
                400,
                6000,
                4000,
                "category:food.groceries",
                "category:food.dining",
            ),
            (
                "Marks & Spencer",
                "2026-06-08",
                1000,
                650,
                10000,
                6500,
                "category:shopping.general",
                "category:food.groceries",
            ),
            (
                "Fallon & Byrne",
                "2026-05-21",
                850,
                500,
                8500,
                5000,
                "category:food.groceries",
                "category:health",
            ),
        ],
        3 => [
            (
                "Tesco Extra",
                "2026-06-11",
                600,
                400,
                6000,
                4000,
                "category:food.groceries",
                "category:food.dining",
            ),
            (
                "Sainsbury Fallowfield",
                "2026-06-08",
                1000,
                650,
                10000,
                6500,
                "category:shopping.general",
                "category:food.groceries",
            ),
            (
                "Booths MediaCity",
                "2026-05-21",
                850,
                500,
                8500,
                5000,
                "category:food.groceries",
                "category:health",
            ),
        ],
        4 => [
            (
                "DMart Powai",
                "2026-06-11",
                600,
                400,
                6000,
                4000,
                "category:food.groceries",
                "category:food.dining",
            ),
            (
                "Nature's Basket",
                "2026-06-08",
                1000,
                650,
                10000,
                6500,
                "category:shopping.general",
                "category:food.groceries",
            ),
            (
                "Blinkit Haul",
                "2026-05-21",
                850,
                500,
                8500,
                5000,
                "category:food.groceries",
                "category:utilities.bills",
            ),
        ],
        5 => [
            (
                "PCC Community",
                "2026-06-11",
                600,
                400,
                6000,
                4000,
                "category:food.groceries",
                "category:food.dining",
            ),
            (
                "Fred Meyer Ballard",
                "2026-06-08",
                1000,
                650,
                10000,
                6500,
                "category:shopping.general",
                "category:food.groceries",
            ),
            (
                "Trader Joe's QA",
                "2026-05-21",
                850,
                500,
                8500,
                5000,
                "category:food.groceries",
                "category:health",
            ),
        ],
        6 => [
            (
                "Rewe Center",
                "2026-06-11",
                600,
                400,
                6000,
                4000,
                "category:food.groceries",
                "category:food.dining",
            ),
            (
                "Edeka Kreuzberg",
                "2026-06-08",
                1000,
                650,
                10000,
                6500,
                "category:shopping.general",
                "category:food.groceries",
            ),
            (
                "Bio Company",
                "2026-05-21",
                850,
                500,
                8500,
                5000,
                "category:food.groceries",
                "category:health",
            ),
        ],
        7 => [
            (
                "Waitrose Comely",
                "2026-06-11",
                600,
                400,
                6000,
                4000,
                "category:food.groceries",
                "category:food.dining",
            ),
            (
                "M&S Foodhall",
                "2026-06-08",
                1000,
                650,
                10000,
                6500,
                "category:shopping.general",
                "category:food.groceries",
            ),
            (
                "Scotmid Marchmont",
                "2026-05-21",
                850,
                500,
                8500,
                5000,
                "category:food.groceries",
                "category:health",
            ),
        ],
        8 => [
            (
                "King Soopers",
                "2026-06-11",
                600,
                400,
                6000,
                4000,
                "category:food.groceries",
                "category:food.dining",
            ),
            (
                "Natural Grocers",
                "2026-06-08",
                1000,
                650,
                10000,
                6500,
                "category:shopping.general",
                "category:food.groceries",
            ),
            (
                "Sprouts Market",
                "2026-05-21",
                850,
                500,
                8500,
                5000,
                "category:food.groceries",
                "category:health",
            ),
        ],
        _ => [
            (
                "Lulu Hypermarket",
                "2026-06-11",
                600,
                400,
                6000,
                4000,
                "category:food.groceries",
                "category:food.dining",
            ),
            (
                "Reliance Signature",
                "2026-06-08",
                1000,
                650,
                10000,
                6500,
                "category:shopping.general",
                "category:food.groceries",
            ),
            (
                "Margin Free Mart",
                "2026-05-21",
                850,
                500,
                8500,
                5000,
                "category:food.groceries",
                "category:utilities.bills",
            ),
        ],
    }
}

fn world_organic_notes(world_idx: usize) -> [(&'static str, &'static str); 6] {
    match world_idx {
        0 => [
            (
                "Chikmagalur roast notes",
                "Tried washed AA beans from the estate counter; bright citrus finish on pour-over.",
            ),
            (
                "Indiranagar power cuts",
                "Backup inverter held the router and study lamp for nearly four hours during maintenance.",
            ),
            (
                "Cubbon sunrise loop",
                "Best shade stays along the bamboo alley before 7am before weekend traffic picks up.",
            ),
            (
                "Water purifier service",
                "Membrane swap due every 18 months; technician leaves invoice inside the utility drawer.",
            ),
            (
                "Ulsoor paddle times",
                "Early Saturday slots open at 6:30am and rarely fill up during monsoon drizzle.",
            ),
            (
                "Filter steel tumbler sizes",
                "Keep the 150ml pair for guests and the taller brass set for morning decoction.",
            ),
        ],
        1 => [
            (
                "Barton Springs hours",
                "Early morning lap swim stays free until 8am; bring a dry towel for the shaded lawn.",
            ),
            (
                "Brisket smoking timings",
                "Post oak coals settle cleanly around 250F; wrap butcher paper past stall at 165F.",
            ),
            (
                "Cedar fever pollen log",
                "Air purifier filter darkens fast in January; swap HEPA cartridge after peak winds.",
            ),
            (
                "Lady Bird kayak launch",
                "Parking under the bridge clears quickly after 4pm on weekdays.",
            ),
            (
                "Limestone patio sealant",
                "Apply matte stone sealer every second spring after pressure washing the flagstones.",
            ),
            (
                "Salsa verde ratio",
                "Charred tomatillos, half a serrano, cilantro stems, and fresh lime squeezed cold.",
            ),
        ],
        2 => [
            (
                "Howth cliff tide times",
                "Low tide exposes the lower pebble path around noon; pack a windproof shell.",
            ),
            (
                "Phoenix Park deer spots",
                "Evening light near Papal Cross draws the herd out onto the open cricket meadow.",
            ),
            (
                "Peat briquette storage",
                "Stack timber and briquettes on cedar slats away from the damp garden wall.",
            ),
            (
                "Soda bread starter",
                "Wholemeal flour with cold buttermilk and a level teaspoon of bread soda.",
            ),
            (
                "Dart leap card topup",
                "Monthly commuter cap hits smoothly if tapped on both entry and exit readers.",
            ),
            (
                "Georgian sash draft tape",
                "Brush seals on the front study window stopped rattling through Atlantic gusts.",
            ),
        ],
        3 => [
            (
                "Peak District bus times",
                "Hope Valley train beats weekend parking; carry waterproof gaiters after heavy rain.",
            ),
            (
                "Canal towpath lighting",
                "North stretch near Ancoats is dimly lit past 6pm so clip the rear bike blinky.",
            ),
            (
                "Sourdough hydration notes",
                "72 percent hydration handles strong white bread flour cleanly with two coil folds.",
            ),
            (
                "Radiator bleed schedule",
                "Top bedroom panel traps air each autumn; brass key sits beside the boiler switch.",
            ),
            (
                "Northern Quarter vinyl finds",
                "Back crate carries original jazz pressings under twenty quid on Thursdays.",
            ),
            (
                "Loft insulation quotes",
                "Two contractors recommended topping rockwool depth up to 270mm before winter.",
            ),
        ],
        4 => [
            (
                "Marine Drive evening breeze",
                "Best walk starts past Nariman Point around 6:15pm once office buses disperse.",
            ),
            (
                "Monsoon shoe drying",
                "Cedar shoe trees plus newspaper swap overnight prevents leather mildew.",
            ),
            (
                "Vada pav spice mix",
                "Dry-roasted garlic, grated copra, red chilli, and coarse salt pounded lightly.",
            ),
            (
                "Juhu ferry timetable",
                "Check tide notices before heading to the jetty during rough July swells.",
            ),
            (
                "AC coil rinse log",
                "Split unit in the study runs quieter after rinsing mesh screens every six weeks.",
            ),
            (
                "Bandra library hours",
                "Quiet reading desk on the second floor opens at 10am sharp on Saturdays.",
            ),
        ],
        5 => [
            (
                "Ferry deck bike lanes",
                "Roll onto the Bainbridge vessel ahead of cars and buckle the front wheel strap.",
            ),
            (
                "Cedar plank salmon prep",
                "Soak plank an hour in salted water before placing fillets skin-side down.",
            ),
            (
                "Rain barrel overflow",
                "Flush roof gutter screens ahead of November storms so the downspout flows clear.",
            ),
            (
                "Ballard locks salmon run",
                "Viewing windows show steady sockeye traffic between late June and August.",
            ),
            (
                "Roaster subscription pause",
                "Skip the next delivery cycle before leaving for the Olympic Peninsula loop.",
            ),
            (
                "Moss roof treatment",
                "Zinc strip along the ridge slows shingle regrowth on the shaded north slope.",
            ),
        ],
        6 => [
            (
                "Spreewald kayak route",
                "Start from Lubbenau dock early to avoid tour punts along the narrow channels.",
            ),
            (
                "Winter tire changeover",
                "Swap to all-season treads once overnight temps dip below 7C consistently.",
            ),
            (
                "Rye starter feeding",
                "Equal weight dark rye and lukewarm water keeps the jar bubbly inside the cupboard.",
            ),
            (
                "Tempelhof sunset wind",
                "Kite fliers gather near the west runway gate whenever breezes pass 18 km/h.",
            ),
            (
                "Radiator thermostat dial",
                "Setting hallways to level 2 prevents moisture buildup without wasting district heat.",
            ),
            (
                "U-Bahn bike pass rules",
                "Peak weekday cars restrict folding bikes less than full commuter frames.",
            ),
        ],
        7 => [
            (
                "Pentland ridge shelter",
                "Bothy sits below the saddle and breaks westerly sleet along the green loop.",
            ),
            (
                "Marmalade batch ratios",
                "Seville oranges give firm set after slow simmer and a sharp overnight steep.",
            ),
            (
                "Tenement stair rota",
                "Ground landing sweep rotates first Sunday each month among flat residents.",
            ),
            (
                "Portobello swim notes",
                "Neoprene gloves help on breezy mornings when Firth water sits near 9C.",
            ),
            (
                "Sash cord tension",
                "Upper kitchen frame slips an inch; joiner quoted new waxed hemp cord.",
            ),
            (
                "Highland rail sleeper",
                "Book upper cabin berths early for autumn weekends toward Fort William.",
            ),
        ],
        8 => [
            (
                "Front Range snow tires",
                "Chains stay in the trunk compartment from October through late April.",
            ),
            (
                "Green chile freezer bags",
                "Roast Hatch pods outdoors, peel warm, and flatten quart pouches to stack cleanly.",
            ),
            (
                "Trailhead pass sticker",
                "Annual state parks tag stays visible inside the windshield lower left corner.",
            ),
            (
                "High-altitude baking tweaks",
                "Cut baking powder slightly and bump oven heat 15F above sea-level recipes.",
            ),
            (
                "Bike tune torque specs",
                "Carbon stem bolts max out at 5 Nm; re-grease seatpost clamp after muddy rides.",
            ),
            (
                "Sprinkler blowout date",
                "Schedule compressor line purge before the first hard freeze dips below 28F.",
            ),
        ],
        _ => [
            (
                "Backwater ferry schedule",
                "Early boat from Vypeen carries commuters and cycles smoothly past 6:30am.",
            ),
            (
                "Pepper vine staking",
                "Tie climbing shoots along coconut trunk shade before southwest monsoon gusts hit.",
            ),
            (
                "Matta rice soak time",
                "Forty minutes in warm water shortens pressure cooker whistle count cleanly.",
            ),
            (
                "Brass lamp polish",
                "Tamarind pulp and soft ash restore matte sheen without scratching the rim.",
            ),
            (
                "Cardamom drying trays",
                "Spread fresh pods thin over cotton cloth under ceiling fan airflow.",
            ),
            (
                "Verandah tile care",
                "Avoid harsh acid cleaners on Athangudi handmade floors; use mild coconut soap.",
            ),
        ],
    }
}

fn world_organic_tasks(world_idx: usize) -> [&'static str; 6] {
    match world_idx {
        0 => [
            "Clean coffee grinder burrs",
            "Replace kitchen RO pre-filter",
            "Pick up tailoring alterations",
            "Oil teak balcony chairs",
            "Check tyre tread depth",
            "Restock filter steel containers",
        ],
        1 => [
            "Swap HVAC air filter",
            "Tighten patio gate latch",
            "Drop off lawnmower blade",
            "Seal cedar planter edges",
            "Pack cooler ice blocks",
            "Flush tankless water heater",
        ],
        2 => [
            "Clear front rain gutter",
            "Drop coat at dry cleaners",
            "Wax hiking leather boots",
            "Test smoke alarm batteries",
            "Re-oil wooden chopping board",
            "Book annual boiler service",
        ],
        3 => [
            "Bleed upstairs landing radiator",
            "Reproof Gore-Tex rain jacket",
            "Replace bike rear brake pads",
            "Collect parcel from post room",
            "Trim overgrown rosemary bush",
            "Scrub moss off yard steps",
        ],
        4 => [
            "Clean window AC dust mesh",
            "Drop shoes for resoling",
            "Refill mosquito coil tin",
            "Check balcony drain grate",
            "Organize spare charger pouch",
            "Buy fresh tamarind slab",
        ],
        5 => [
            "Flush garden downspout trap",
            "Tighten front fender stays",
            "Sharpen chef knife blade",
            "Restock emergency flashlight cells",
            "Sweep cedar deck needles",
            "Label freezer soup jars",
        ],
        6 => [
            "Inflate commuter gravel tires",
            "Replace kitchen hood charcoal",
            "Bring glass bottles to depot",
            "Wash wool cycling jerseys",
            "Test balcony string lights",
            "Descale kettle heating coil",
        ],
        7 => [
            "Check chimney sweep sticker",
            "Oil sash window pulley",
            "Wash down garden shed glass",
            "Replace door draft excluder",
            "Patch inner tube puncture",
            "Collect dry cleaning parcel",
        ],
        8 => [
            "Drain outdoor garden hose",
            "Swap humidifier wick pad",
            "Lubricate garage door track",
            "Check windshield wiper blades",
            "Pack headlamp spare batteries",
            "Tune ski edge bevels",
        ],
        _ => [
            "Clean verandah floor drains",
            "Stake young pepper vines",
            "Check inverter battery water",
            "Dry cotton bolster cushions",
            "Tighten ceiling fan canopy",
            "Polish brass nilavilakku lamp",
        ],
    }
}

fn world_extra_tasks(world_idx: usize) -> (&'static str, &'static str) {
    match world_idx {
        0 => ("Sort spice tin labels", "Pack rain poncho sleeve"),
        1 => ("Sort patio lantern cords", "Double-check cooler latches"),
        2 => ("Tidy hall umbrella stand", "Confirm dry bag buckle"),
        3 => ("Reorganise boot rack mat", "Inspect tent guy ropes"),
        4 => ("Air monsoon cupboard shelf", "Check ferry ticket barcode"),
        5 => ("Tidy garage bike hooks", "Test camp stove igniter"),
        6 => ("Group spare allen keys", "Charge rear bike light"),
        7 => ("Stack spare peat logs", "Check map case seal"),
        8 => ("Sort pantry mason jars", "Wrap ceramic travel mug"),
        _ => ("Brush woven coir doormat", "Check torch spare cells"),
    }
}

fn world_unfiled_photo(world_idx: usize) -> &'static str {
    match world_idx {
        0 => "Kitchen shelf brass jars",
        1 => "Backyard limestone bench",
        2 => "Rathmines doorstep fern",
        3 => "Didsbury window cactus",
        4 => "Balcony terracotta pot",
        5 => "Ballard porch cedar step",
        6 => "Kreuzberg courtyard bike",
        7 => "Stockbridge brass knocker",
        8 => "Wash Park bench shadow",
        _ => "Verandah afternoon light",
    }
}
