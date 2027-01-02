mod training;
mod writes;

use std::collections::{BTreeMap, BTreeSet};

use base64::Engine as _;
use centraid_assist::check::CheckError;
use centraid_assist::exec::{ActCall, Handle, ReadPlan};
use centraid_assist::gbnf::compile_gbnf_with_prev;
use centraid_assist::ground::{CeixHit, ScreenFocus, VaultMatch};
use centraid_assist::lex::LexedTurn;
use centraid_assist::manifest::{ActionCard, FieldCard, FieldType};
use centraid_assist::math::{DimUnit, Quantity};
use centraid_assist::model::{CancelFlag, GenerateOutput, GenerateRequest, Model, ModelError};
use centraid_assist::parse::{parse_statement, validate_statement};
use centraid_assist::prompt::{
    PromptContext, canonicalize_router_input, format_today_line, render_dynamic_prompt,
    render_static_prefix,
};
use centraid_assist::result::Card;
use centraid_assist::schema::AssistSchema;
use centraid_assist::state::{EntityHandle, Proposal, SessionState};
use centraid_assist::turn::{
    CommitOutcome, QueryResult, SavepointPreview, StarterRead, TurnEngine, TurnOutcome, TurnSource,
    VaultDoor,
};
use centraid_assist_eval::Slice;
use centraid_domain::chat_dialect::{
    SELECT_PREFIX, select_cols, select_scalar, select_where, subquery_ids,
};
use jiff::Span;
use jiff::civil::Date;

use crate::corpus::{self, CorpusBank};
use crate::gbnf::gbnf_accepts;
use crate::rng::SeededRng;
use crate::synth::{DatasetRecord, Split, canonical_prompt_stem, normalize};
use crate::typos::maybe_apply_typo;
use crate::vision::{CardKind, inject_ocr_noise, render_synthetic_card_png_bytes};
use crate::weights::render_weighted_tokens;
use crate::worlds::{ResolvedItem, SeededWorld, seed_world, world_indices_for};
use writes::{synthetic, write};

struct StaticModel {
    text: String,
}

impl Model for StaticModel {
    fn generate(
        &self,
        _request: &GenerateRequest,
        _on_token: &mut dyn FnMut(&str),
    ) -> Result<GenerateOutput, ModelError> {
        Ok(GenerateOutput {
            text: self.text.clone(),
            decision_prob: Some(1.0),
            clarify_prob: None,
            tokens_generated: 8,
        })
    }

    fn has_vision(&self) -> bool {
        true
    }

    fn has_adapter(&self) -> bool {
        true
    }
}

struct CachingDoor<'a, D: VaultDoor> {
    inner: &'a D,
    matches: Vec<VaultMatch>,
}

impl<D: VaultDoor> VaultDoor for CachingDoor<'_, D> {
    fn dry_run_savepoint(
        &self,
        calls: &[ActCall],
        tz: &str,
    ) -> Result<SavepointPreview, CheckError> {
        self.inner.dry_run_savepoint(calls, tz)
    }

    fn commit_pending(&self, proposal: &Proposal, tz: &str) -> Result<CommitOutcome, String> {
        self.inner.commit_pending(proposal, tz)
    }

    fn execute_query(&self, query: &ReadPlan, tz: &str) -> Result<QueryResult, String> {
        self.inner.execute_query(query, tz)
    }

    fn execute_scoped_query(
        &self,
        query: &ReadPlan,
        state: &SessionState,
        tz: &str,
    ) -> Result<QueryResult, String> {
        self.inner.execute_scoped_query(query, state, tz)
    }

    fn peek_scoped_query(
        &self,
        query: &ReadPlan,
        state: &SessionState,
        tz: &str,
    ) -> Result<Option<QueryResult>, String> {
        self.inner.peek_scoped_query(query, state, tz)
    }

    fn turn_source(&self) -> TurnSource {
        self.inner.turn_source()
    }

    fn starter_read(&self, question: &str, tz: &str) -> Result<StarterRead, String> {
        self.inner.starter_read(question, tz)
    }

    fn note_body(&self, id: &str) -> Option<String> {
        self.inner.note_body(id)
    }

    fn full_record_text(&self, kind: &str, id: &str) -> Option<String> {
        self.inner.full_record_text(kind, id)
    }

    fn trashed_match(&self, kind: &str, query: &str) -> Option<String> {
        self.inner.trashed_match(kind, query)
    }

    fn screen_focus(&self, state: &SessionState) -> Option<ScreenFocus> {
        self.inner.screen_focus(state)
    }

    fn resolve_mention(
        &self,
        surface: &str,
        allowed_kinds: &[&str],
        state: &SessionState,
    ) -> Vec<CeixHit> {
        self.inner.resolve_mention(surface, allowed_kinds, state)
    }

    fn resolve_trashed_mention(&self, surface: &str, allowed_kinds: &[&str]) -> Vec<CeixHit> {
        self.inner.resolve_trashed_mention(surface, allowed_kinds)
    }

    fn ground_matches(
        &self,
        _user_text: &str,
        _state: &SessionState,
        _tz: &str,
    ) -> Vec<VaultMatch> {
        self.matches.clone()
    }

    fn grounded_cards(
        &self,
        context: &Handle,
        state: &SessionState,
        tz: &str,
    ) -> Result<Vec<Card>, String> {
        self.inner.grounded_cards(context, state, tz)
    }

    fn revalidate_entities(&self, entities: &mut [EntityHandle]) {
        self.inner.revalidate_entities(entities);
    }

    fn vault_now_iso(&self, tz: &str) -> Option<String> {
        self.inner.vault_now_iso(tz)
    }

    fn read_scalar_time(&self, kind: &str, id: &str) -> Option<String> {
        self.inner.read_scalar_time(kind, id)
    }

    fn eval_binding(
        &self,
        query: &ReadPlan,
        select_col: Option<&str>,
        state: &SessionState,
        tz: &str,
    ) -> Result<Option<(Quantity, String)>, String> {
        self.inner.eval_binding(query, select_col, state, tz)
    }

    fn account_currencies(&self) -> Vec<(String, String, bool)> {
        self.inner.account_currencies()
    }
}

#[derive(Clone)]
struct Candidate {
    slice: Slice,
    world_idx: usize,
    anchor: Date,
    hour: i8,
    minute: i8,
    user_text: String,
    prev_ask: Option<String>,
    prev_stmt: Option<String>,
    prev_results: Vec<VaultMatch>,
    prev_val: Option<String>,
    focus: Option<(String, String)>,
    pending: Option<String>,
    pending_proposal: Option<Proposal>,
    undo: Option<String>,
    extra_actions: Vec<ActionCard>,
    ocr_lines: Vec<String>,
    image_card: Option<(CardKind, String)>,
    target_builder: TargetSpec,
    allow_repeat_text: bool,
    allow_typo: bool,
    tag: &'static str,
    pair: Option<String>,
}

fn sample(
    rng: &mut SeededRng,
    slice: Slice,
    wi: usize,
    text: String,
    target: TargetSpec,
    tag: &'static str,
) -> Candidate {
    Candidate {
        slice,
        world_idx: wi,
        anchor: random_anchor(rng),
        hour: 9 + (rng.gen_range(9) as i8),
        minute: if rng.gen_range(2) == 0 { 0 } else { 30 },
        user_text: text,
        prev_ask: None,
        prev_stmt: None,
        prev_results: Vec::new(),
        prev_val: None,
        focus: None,
        pending: None,
        pending_proposal: None,
        undo: None,
        extra_actions: Vec::new(),
        ocr_lines: Vec::new(),
        image_card: None,
        target_builder: target,
        allow_repeat_text: false,
        allow_typo: true,
        pair: None,
        tag,
    }
}

#[derive(Clone)]
struct StepSpec {
    op: &'static str,
    args: Vec<ArgSpec>,
}

#[derive(Clone)]
enum TargetSpec {
    Fixed(String),
    Do {
        op: &'static str,
        args: Vec<ArgSpec>,
    },
    MultiDo(Vec<StepSpec>),
    SelectMatch {
        table: &'static str,
        cols: &'static str,
        kind: &'static str,
        item: ResolvedItem,
        template: String,
        fallback_ref_in_text: Option<String>,
    },
}

#[derive(Clone)]
enum ArgSpec {
    Raw(&'static str, String),
    Measured(&'static str, usize, DimUnit),
    EntityRef {
        field: &'static str,
        kind: &'static str,
        item: ResolvedItem,
        fallback_name: Option<String>,
    },
    ListRef {
        field: &'static str,
        kind: &'static str,
        item: ResolvedItem,
        fallback_name: String,
    },
}

const MONTHS: &[(&str, &str)] = &[
    ("January", "january"),
    ("February", "february"),
    ("March", "march"),
    ("April", "april"),
    ("May", "may"),
    ("June", "june"),
    ("July", "july"),
    ("August", "august"),
    ("September", "september"),
    ("October", "october"),
    ("November", "november"),
    ("December", "december"),
];

const WEEKDAYS: &[(&str, &str)] = &[
    ("Monday", "monday"),
    ("Tuesday", "tuesday"),
    ("Wednesday", "wednesday"),
    ("Thursday", "thursday"),
    ("Friday", "friday"),
    ("Saturday", "saturday"),
    ("Sunday", "sunday"),
];

const TIMES: &[(&str, &str)] = &[
    ("9am", "09:00"),
    ("10:30am", "10:30"),
    ("11am", "11:00"),
    ("12:30pm", "12:30"),
    ("2pm", "14:00"),
    ("3:30pm", "15:30"),
    ("5pm", "17:00"),
    ("6pm", "18:00"),
    ("6:30pm", "18:30"),
    ("7:30pm", "19:30"),
    ("8pm", "20:00"),
];

pub(crate) const WEIGHT_TIMES: &[(&str, &str)] = &[
    ("today at 7:30 am", "today 07:30"),
    ("today at 8:00 am", "today 08:00"),
    ("today at 6:45 pm", "today 18:45"),
    ("yesterday at 7:30 am", "yesterday 07:30"),
    ("yesterday at 8:00 am", "yesterday 08:00"),
    ("yesterday at 9:15 pm", "yesterday 21:15"),
];

const CATS: &[(&str, &str)] = &[
    ("groceries", "Groceries"),
    ("dining", "Dining"),
    ("dining out", "Dining"),
    ("transport", "Transport"),
    ("utilities", "Utilities"),
    ("health", "Health"),
    ("shopping", "Shopping"),
    ("fuel", "Fuel"),
    ("fun", "Fun"),
];

const REL_WHENS: &[(&str, &str)] = &[
    ("today", "today"),
    ("tomorrow", "tomorrow"),
    ("next monday", "next monday"),
    ("next friday", "next friday"),
    ("next tuesday", "next tuesday"),
    ("next thursday", "next thursday"),
    ("this weekend", "this weekend"),
];

const REL_TIMED_WHENS: &[(&str, &str)] = &[
    ("today", "today"),
    ("tomorrow", "tomorrow"),
    ("next monday", "next monday"),
    ("next friday", "next friday"),
    ("next tuesday", "next tuesday"),
    ("next thursday", "next thursday"),
];

const WRITE_REL_WHENS: &[(&str, &str)] = &[
    ("today", "today"),
    ("tomorrow", "tomorrow"),
    ("day after tomorrow", "day after tomorrow"),
    ("next week", "next week"),
    ("next monday", "next monday"),
    ("next friday", "next friday"),
    ("next tuesday", "next tuesday"),
    ("next thursday", "next thursday"),
    ("this weekend", "this weekend"),
    ("Monday", "monday"),
    ("Tuesday", "tuesday"),
    ("Wednesday", "wednesday"),
    ("Thursday", "thursday"),
    ("Friday", "friday"),
    ("Saturday", "saturday"),
    ("Sunday", "sunday"),
];

const WRITE_TIMED_WHENS: &[(&str, &str)] = &[
    ("today", "today"),
    ("tomorrow", "tomorrow"),
    ("day after tomorrow", "day after tomorrow"),
    ("next monday", "next monday"),
    ("next friday", "next friday"),
    ("next tuesday", "next tuesday"),
    ("next thursday", "next thursday"),
    ("Monday", "monday"),
    ("Tuesday", "tuesday"),
    ("Wednesday", "wednesday"),
    ("Thursday", "thursday"),
    ("Friday", "friday"),
    ("Saturday", "saturday"),
    ("Sunday", "sunday"),
];

const REPEAT_RULES: &[(&str, &str)] = &[
    ("every day", "FREQ=DAILY"),
    ("daily", "FREQ=DAILY"),
    ("every weekday", "FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR"),
    ("on weekdays", "FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR"),
    ("every Monday and Thursday", "FREQ=WEEKLY;BYDAY=MO,TH"),
    ("every Wednesday and Friday", "FREQ=WEEKLY;BYDAY=WE,FR"),
    ("every month", "FREQ=MONTHLY"),
    ("monthly", "FREQ=MONTHLY"),
    ("every Sunday", "FREQ=WEEKLY;BYDAY=SU"),
    ("on Sundays", "FREQ=WEEKLY;BYDAY=SU"),
    ("every Tuesday", "FREQ=WEEKLY;BYDAY=TU"),
    ("every Saturday", "FREQ=WEEKLY;BYDAY=SA"),
    ("every two weeks", "FREQ=WEEKLY;INTERVAL=2"),
    ("biweekly", "FREQ=WEEKLY;INTERVAL=2"),
];

const UNIT_PAIRS: &[(&str, &str, usize, usize)] = &[
    ("km", "mi", 2, 120),
    ("mi", "km", 1, 80),
    ("m", "ft", 5, 400),
    ("ft", "m", 6, 500),
    ("cm", "in", 10, 220),
    ("in", "cm", 4, 90),
    ("kg", "lb", 2, 140),
    ("lb", "kg", 5, 250),
    ("g", "oz", 50, 1200),
    ("oz", "g", 2, 40),
    ("l", "cup", 1, 10),
    ("l", "ml", 1, 12),
    ("ml", "fl_oz", 50, 950),
    ("c", "f", 0, 42),
    ("f", "c", 32, 110),
    ("hr", "min", 1, 12),
    ("min", "s", 2, 60),
    ("weeks", "days", 2, 24),
];

const NEW_TASKS_TRAIN: &[&str] = &[
    "call the plumber",
    "pick up dry cleaning",
    "renew library books",
    "buy oat milk",
    "drop off parcel at post office",
    "email the accountant",
    "schedule car wash",
    "order new kettle descaler",
    "submit expense claim",
    "pack gym bag",
    "water the balcony herbs",
    "book dentist checkup",
    "replace smoke alarm battery",
    "text mum back",
    "check passport expiry",
    "print boarding passes",
    "trim balcony jasmine",
    "backup laptop photos",
    "collect parcel from lobby",
    "cancel trial subscription",
    "fix bike rear brake",
    "send birthday card",
    "pick up prescription",
    "sort pantry shelves",
    "pay water bill",
    "buy coffee beans",
    "wipe kitchen extractor",
    "clean fridge drawer",
    "charge camera batteries",
    "return borrowed drill",
    "donate old jackets",
    "review insurance quote",
    "swap toothbrush head",
    "book train seats",
    "measure hallway curtain",
    "file warranty card",
    "order printer paper",
    "call vet about checkup",
    "check tire pressure",
    "top up metro card",
];

const NEW_TASKS_VAL: &[&str] = &[
    "drop clothes at tailor",
    "renew park pass",
    "call optometrist office",
    "restock dish soap",
    "wash hiking boots",
    "submit studio invoice",
    "pick up hardware screws",
    "water front yard sage",
    "order ceramic glaze",
    "return library novel",
    "send thank-you postcard",
    "oil backyard gate hinge",
    "vacuum guest bedroom",
    "schedule tire rotation",
];

const NEW_TASKS_TEST: &[&str] = &[
    "book ferry ticket",
    "pick up spices from market",
    "call tailor for pickup",
    "replace kitchen bulb",
    "clean ceiling fan blades",
    "send courier receipt",
    "water courtyard curry plant",
    "order dry bag strap",
    "check inverter battery water",
    "mail signed lease copy",
    "sharpen chef knife",
    "buy filter coffee chicory",
    "service ceiling fan",
    "refill gas cylinder",
];

const TRAP_TASKS: &[&str] = &[
    "annual fire alarm test",
    "weekly team retro notes",
    "monthly rent invoice check",
    "daily water reading log",
    "annual passport scan check",
    "weekly meal prep plan",
    "monthly pharmacy refill",
    "daily expense reconciliation",
];

const NEW_EVENTS_TRAIN: &[&str] = &[
    "team sync",
    "coffee catch-up",
    "dentist appointment",
    "lunch break",
    "product review",
    "physiotherapy session",
    "guitar lesson",
    "morning jog",
    "haircut",
    "book club",
    "vet visit",
    "parent call",
    "run club",
    "design critique",
    "sprint planning",
    "dinner reservation",
    "piano practice",
    "evening walk",
    "tax consultation",
    "climbing session",
    "mobility drill",
    "yoga class",
    "cycling loop",
    "budget check-in",
];

const NEW_EVENTS_VAL: &[&str] = &[
    "landscape walk",
    "kiln unloading",
    "pottery studio block",
    "trailhead meetup",
    "nursery pickup",
    "site grading review",
    "coffee chat",
    "optometry visit",
];

const NEW_EVENTS_TEST: &[&str] = &[
    "harbour review",
    "kayak warmup",
    "biennale walk",
    "spice market run",
    "ferry briefing",
    "cargo call",
    "verandah chai",
    "music rehearsal",
];

const TRAP_EVENTS: &[&str] = &[
    "annual checkup",
    "weekly budget walkthrough",
    "monthly landlord chat",
    "daily coffee tasting",
    "annual dentist cleaning",
    "weekly design showcase",
    "monthly insurance review",
    "daily commute debrief",
];

const NEW_PEOPLE_TRAIN: &[(&str, &str, &str)] = &[
    ("Asha Menon", "+91 98451 10203", "asha.menon@example.in"),
    (
        "Gavin Brooks",
        "+1 512 555 0149",
        "gavin.brooks@example.com",
    ),
    (
        "Sonia Malik",
        "+44 7700 920114",
        "sonia.malik@example.co.uk",
    ),
    (
        "Tomasz Nowak",
        "+49 170 555 0182",
        "tomasz.nowak@example.de",
    ),
    ("Rhea Kulkarni", "+91 98203 44512", "rhea.k@example.in"),
    ("Donal Murphy", "+353 87 555 0193", "donal.m@example.ie"),
    ("Keiko Watanabe", "+1 206 555 0178", "keiko.w@example.com"),
    ("Bram Jansen", "+44 7700 920445", "bram.j@example.co.uk"),
    ("Farida Shaikh", "+91 98332 71029", "farida.s@example.in"),
    ("Niall Byrne", "+353 86 555 0164", "niall.b@example.ie"),
    ("Mina Cho", "+1 512 555 0131", "mina.cho@example.com"),
    ("Jatin Rao", "+91 97401 66789", "jatin.rao@example.in"),
    ("Freya Lind", "+49 172 555 0147", "freya.lind@example.de"),
    ("Callum Kerr", "+44 7700 920891", "callum.k@example.co.uk"),
    ("Anika Joshi", "+91 98802 12398", "anika.joshi@example.in"),
    ("Samir Patel", "+1 206 555 0152", "samir.p@example.com"),
];

const NEW_PEOPLE_VAL: &[(&str, &str, &str)] = &[
    ("Hector Ruiz", "+1 303 555 0145", "hector.ruiz@example.com"),
    ("Phoebe Lin", "+1 303 555 0172", "phoebe.lin@example.com"),
    ("Devon Hale", "+1 303 555 0196", "devon.hale@example.com"),
    ("Camille Roy", "+1 303 555 0138", "camille.roy@example.com"),
];

const NEW_PEOPLE_TEST: &[(&str, &str, &str)] = &[
    ("Karthik Nair", "+91 98471 44510", "karthik.n@example.in"),
    ("Shalini Pillai", "+91 94472 55620", "shalini.p@example.in"),
    ("Joseph Mathews", "+91 98461 66730", "joseph.m@example.in"),
    ("Reshma Varma", "+91 98951 77840", "reshma.v@example.in"),
];

const NEW_PLACES_TRAIN: &[(&str, &str)] = &[
    ("Bluebottle Roastery", "14 Church Street"),
    ("Civic Library", "88 Market Square"),
    ("Riverside Tennis Courts", "21 Canal Road"),
    ("Harbor Hardware", "5 Dock Lane"),
    ("Oakwood Bakery", "112 Pine Avenue"),
    ("Meadow Vet Clinic", "47 Station Road"),
    ("Westside Climbing Gym", "9 Foundry Street"),
    ("Sunbeam Laundry", "31 Garden Walk"),
    ("Greenhouse Nursery", "64 Hill Road"),
    ("Central Post Depot", "18 Bridge Terrace"),
    ("Lakeside Boathouse", "7 Shore Drive"),
    ("Corner Frame Shop", "53 Elm Street"),
];

const NEW_PLACES_VAL: &[(&str, &str)] = &[
    ("Mesa Clay Studio", "412 Pearl Street"),
    ("Flatiron Trailhead", "90 Baseline Road"),
    ("Aspen Nursery", "18 Broadway"),
    ("Front Range Bakery", "225 Steele Street"),
];

const NEW_PLACES_TEST: &[(&str, &str)] = &[
    ("Jew Town Spice Co", "14 Bazaar Road"),
    ("Vypeen Ferry Pier", "2 Harbour Promenade"),
    ("Ernakulam Book Stall", "77 MG Road"),
    ("Marine Kayak Club", "11 Backwater Lane"),
];

const REL_KINDS: &[&str] = &[
    "sister",
    "brother",
    "partner",
    "mother",
    "father",
    "colleague",
    "neighbor",
];

const REL_NAMES: &[&str] = &[
    "Tara", "Devon", "Meera", "Owen", "Nora", "Suresh", "Liam", "Priya", "Clara", "Rohan",
];

const NEW_ITEMS: &[&str] = &[
    "basil",
    "lemons",
    "chickpeas",
    "sourdough",
    "turmeric",
    "peanut butter",
    "frozen peas",
    "ginger",
    "mint",
    "olive oil",
    "cinnamon",
    "walnuts",
    "dark chocolate",
    "sesame seeds",
    "tamarind",
    "lentils",
];

const NEW_NOTES_TRAIN: &[(&str, &str)] = &[
    (
        "Router placement",
        "Put the mesh node beside the bookshelf away from the microwave.",
    ),
    ("Coffee dial-in", "18g in, 38g out in 27 seconds at 93C."),
    (
        "Gift box ideas",
        "Wool socks, ceramic mug, dark chocolate bar.",
    ),
    (
        "Packing basics",
        "Passport, charger, rain shell, lip balm, water bottle.",
    ),
    (
        "Weekend reads",
        "Start The Left Hand of Darkness after finishing chapter six.",
    ),
    (
        "Paint swatches",
        "Warm chalk for hallway, muted sage for study wall.",
    ),
    (
        "Bike maintenance",
        "Check chain stretch at 2500 km and top sealant every 4 months.",
    ),
    (
        "Plumber visit",
        "Inspect kitchen trap gasket and balcony drain outlet.",
    ),
    (
        "Bookshop wishlist",
        "Small Things Like These, Piranesi, Braiding Sweetgrass.",
    ),
    (
        "Garden compost",
        "Keep dry leaves layered 2 to 1 against kitchen scraps.",
    ),
];

const NEW_NOTES_VAL: &[(&str, &str)] = &[
    (
        "Mulch order",
        "Three cubic yards cedar bark from Front Range Landscape.",
    ),
    ("Kiln log", "Bisque cone 04 took 8 hours with slow preheat."),
    (
        "Trail layers",
        "Merino tee, light fleece, wind shell for pass crossing.",
    ),
];

const NEW_NOTES_TEST: &[(&str, &str)] = &[
    (
        "Monsoon checklist",
        "Check terrace gutter mesh and window rubber seals.",
    ),
    (
        "Spice restock",
        "Tellicherry pepper, green cardamom, roasted fenugreek.",
    ),
    (
        "Kayak notes",
        "Rinse paddle shafts with fresh water after every session.",
    ),
];

const PERSON_NOTES: &[&str] = &[
    "allergic to peanuts",
    "prefers oat milk",
    "holds our spare flat key",
    "works remote on fridays",
    "loves mystery novels",
    "lactose intolerant",
    "travels often for conferences",
    "allergic to shellfish",
];

const TOUCH_NOTES: &[&str] = &[
    "caught up on travel plans",
    "talked through project timeline",
    "shared book recommendations",
    "planned next weekend dinner",
    "checked in after moving flats",
    "swapped coffee bean tips",
    "discussed Q1 roadmap",
    "confirmed wedding RSVP",
];

const MEMOS: &[&str] = &[
    "team dinner",
    "client lunch",
    "office supply run",
    "birthday treat",
    "monthly refill",
    "weekend groceries",
    "work travel",
    "shared cab",
];

const ROLES: &[&str] = &[
    "architect",
    "accountant",
    "physical therapist",
    "product designer",
    "editor",
    "veterinarian",
    "tutor",
    "engineer",
];

const ORGS: &[&str] = &[
    "Northstar Labs",
    "Harbor Clinic",
    "Civic Press",
    "Oak Street Studio",
    "Summit Partners",
    "Beacon Health",
];

const ACCT_TYPES: &[(&str, &str)] = &[
    ("checking", "checking"),
    ("savings", "savings"),
    ("credit card", "credit_card"),
    ("cash", "cash"),
];

const HANDLES: &[&str] = &[
    "@maya.draws",
    "@trailrunner",
    "@studio_notes",
    "@coffee_log",
    "@urban_bike",
    "@coastal_kayak",
];

const NEW_CATS: &[&str] = &[
    "Pets",
    "Gardening",
    "Music",
    "Stationery",
    "Hobbies",
    "Parking",
    "Gifts",
    "Repairs",
    "Sports",
    "Laundry",
];

const NEW_ALBUMS: &[&str] = &[
    "Spring Walk",
    "Kitchen Remodel",
    "Weekend Hike",
    "Family Dinner",
    "Rainy Days",
    "Coastal Trip",
];

const NEW_LISTS: &[&str] = &[
    "Hardware Run",
    "Moving Checklist",
    "Party Prep",
    "Tax Prep",
    "Car Care",
    "Weekend Chores",
];

const NEW_NOTEBOOKS: &[&str] = &[
    "Field Notes",
    "Recipes",
    "Reading Log",
    "Workshop",
    "Garden Plan",
];

const NEW_FOLDERS: &[&str] = &[
    "Warranties",
    "Receipts",
    "Tax Filings",
    "Travel Docs",
    "Medical",
];

const NEW_WORKOUT_TITLES: &[&str] = &[
    "Morning river loop",
    "Hill repeats",
    "Easy recovery jog",
    "Tempo park run",
    "Evening canal walk",
    "Trail ridge climb",
    "Coffee ride",
    "Coastal spin",
];

const DRAFT_TOPICS_TRAIN: &[&str] = &[
    "declining a meeting politely",
    "asking for a deadline extension",
    "follow-up after networking coffee",
    "thank-you note after an interview",
    "rescheduling Friday lunch",
    "requesting a deposit refund",
    "letting the landlord know about a leak",
    "confirming airport pickup timing",
    "pushing back a vendor quote",
    "sending quick birthday wishes",
    "asking a neighbour to collect a parcel",
    "introducing two colleagues over email",
];
const DRAFT_TOPICS_VAL: &[&str] = &[
    "cancelling a studio booking",
    "checking on an invoice delay",
    "confirming trail carpool seats",
    "thanking a pottery instructor",
];
const DRAFT_TOPICS_TEST: &[&str] = &[
    "delaying a ferry reservation",
    "sharing spice shop directions",
    "checking on appliance warranty service",
    "asking about monsoon gutter repair",
];

const HOWTO_TRAIN: &[&str] = &[
    "season a cast iron pan",
    "store fresh ginger without drying",
    "wash merino wool safely",
    "remove hard water stains from glass",
    "lubricate a commuter bike chain",
    "waterproof leather hiking boots",
    "prevent gnats in potted herbs",
    "freeze fresh basil cleanly",
    "rescue an overwatered succulent",
    "pack carry-on liquids neatly",
    "balance an overly acidic tomato sauce",
    "hone a stainless chef knife",
];
const HOWTO_VAL: &[&str] = &[
    "store half an avocado overnight",
    "clean burnt grease off a baking tray",
    "descale an electric gooseneck kettle",
    "reproof a breathable rain jacket",
];
const HOWTO_TEST: &[&str] = &[
    "dry wet running shoes overnight",
    "keep whole cardamom pods aromatic",
    "rinse saltwater off a kayak paddle",
    "prevent mildew inside wardrobes",
];

const KNOWLEDGE_TRAIN: &[&str] = &[
    "compound interest",
    "solar eclipses",
    "induction cooktops",
    "heat pump efficiency",
    "credit utilization ratios",
    "index fund rebalancing",
    "tidal cycles and the moon",
    "sourdough autolyse",
    "zone 2 cardio training",
    "cloud buoyancy",
    "rainbow optics",
    "difference between baking soda and powder",
    "LED color temperature",
    "mechanical keyboard switches",
    "lightning formation",
    "blue light and sleep",
];
const KNOWLEDGE_VAL: &[&str] = &[
    "rain shadows",
    "barometric pressure drops",
    "espresso extraction yield",
    "winter tire rubber compounds",
];
const KNOWLEDGE_TEST: &[&str] = &[
    "monsoon wind reversals",
    "spice volatile oils",
    "coriolis effect basics",
    "thermal mass in stone houses",
];

const CHAT_CITIES_TRAIN: &[&str] = &[
    "Bengaluru",
    "London",
    "Tokyo",
    "Toronto",
    "Austin",
    "Berlin",
    "Singapore",
    "Chicago",
    "Dublin",
    "Sydney",
    "Mumbai",
    "Seattle",
    "Edinburgh",
    "Manchester",
    "Amsterdam",
    "Vancouver",
];
const CHAT_CITIES_VAL: &[&str] = &["Denver", "Boulder", "Portland", "Salt Lake City"];
const CHAT_CITIES_TEST: &[&str] = &["Kochi", "Chennai", "Lisbon", "Zurich"];

const LEASE_TOPICS: &[&str] = &[
    "notice period",
    "security deposit",
    "rent escalation",
    "break clause",
    "maintenance terms",
];
const PLANT_TOPICS: &[&str] = &[
    "watering schedule",
    "sunlight needs",
    "misting frequency",
    "balcony plants",
    "snake plant care",
    "fern care",
];

const PREPOSITIONS: &[&str] = &[
    "with", "for", "of", "to", "in", "at", "on", "by", "from", "and", "or", "the", "a", "an",
    "about", "around", "near", "into", "over", "under", "via",
];

const MONTH_NUM_IR: &[(u8, &str, &str)] = &[
    (1, "January", "january"),
    (2, "February", "february"),
    (3, "March", "march"),
    (4, "April", "april"),
    (5, "May", "may"),
    (6, "June", "june"),
    (7, "July", "july"),
    (8, "August", "august"),
    (9, "September", "september"),
    (10, "October", "october"),
    (11, "November", "november"),
    (12, "December", "december"),
];

fn sq(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn fill(template: &str, vars: &[(&str, &str)]) -> String {
    let mut out = template.to_owned();
    for (k, v) in vars {
        out = out.replace(&format!("{{{k}}}"), v);
    }
    out
}

fn fix_list_list(text: String) -> String {
    text.replace(" List list", " List")
        .replace(" list list", " list")
}

fn pick<'a, T>(items: &'a [T], rng: &mut SeededRng) -> &'a T {
    &items[rng.gen_range(items.len())]
}

fn pick_tmpl<'a>(bank: &'a CorpusBank, fam: &str, split: Split, rng: &mut SeededRng) -> &'a str {
    bank.pick(fam, split, rng)
}

fn partial_ref(title: &str, rng: &mut SeededRng, allow_short: bool) -> String {
    if !allow_short {
        return title.to_owned();
    }
    let roll = rng.gen_range(100);
    if roll < 58 {
        return title.to_owned();
    }
    let words: Vec<&str> = title.split_whitespace().collect();
    if words.len() >= 2 {
        let first = words[0];
        let lower_first = first.to_ascii_lowercase();
        if roll < 78
            && first.len() >= 4
            && !matches!(
                lower_first.as_str(),
                "the" | "old" | "new" | "pay" | "buy" | "get" | "add" | "run"
            )
            && !PREPOSITIONS.contains(&lower_first.as_str())
        {
            return first.to_owned();
        }
        let mut take = 2.min(words.len());
        while take < words.len()
            && PREPOSITIONS.contains(&words[take - 1].to_ascii_lowercase().as_str())
        {
            take += 1;
        }
        if take < words.len() {
            let candidate = words[..take].join(" ");
            if !PREPOSITIONS.contains(&words[take - 1].to_ascii_lowercase().as_str()) {
                return candidate;
            }
        }
    }
    title.to_owned()
}

fn amt_text(
    world: &crate::worlds::WorldConfig,
    val: usize,
    rng: &mut SeededRng,
) -> (String, String) {
    let sym = &world.currency_sym;
    let units = centraid_domain::money::minor_units(&world.currency);
    let value = if rng.gen_range(3) == 0 && units > 0 {
        format!("{val}.5{}", "0".repeat(usize::from(units) - 1))
    } else {
        val.to_string()
    };
    (format!("{sym}{value}"), value)
}

fn date_in_year(month_disp: &str, month_canon: &str, day: usize) -> (String, String) {
    (
        format!("{month_disp} {day}"),
        format!("{month_canon} {day}"),
    )
}

fn ordinal_day(day: usize) -> String {
    let suffix = if (11..=13).contains(&(day % 100)) {
        "th"
    } else {
        match day % 10 {
            1 => "st",
            2 => "nd",
            3 => "rd",
            _ => "th",
        }
    };
    format!("{day}{suffix}")
}

fn month_short(month_disp: &str) -> &'static str {
    match month_disp {
        "January" => "Jan",
        "February" => "Feb",
        "March" => "Mar",
        "April" => "Apr",
        "May" => "May",
        "June" => "Jun",
        "July" => "Jul",
        "August" => "Aug",
        "September" => "Sep",
        "October" => "Oct",
        "November" => "Nov",
        _ => "Dec",
    }
}

fn month_day_surface(
    month_disp: &str,
    month_canon: &str,
    day: usize,
    rng: &mut SeededRng,
) -> (String, String) {
    let disp = match rng.gen_range(4) {
        0 => format!("{day} {month_disp}"),
        1 => format!("{month_disp} {day}"),
        2 => format!("{} {day}", month_short(month_disp)),
        _ => format!("{} {month_disp}", ordinal_day(day)),
    };
    (disp, format!("{month_canon} {day}"))
}

fn repeat_due_base(freq_phrase: &str, rng: &mut SeededRng) -> &'static str {
    let low = freq_phrase.to_ascii_lowercase();
    if low.contains("sunday") && !low.contains("and") && rng.gen_range(3) != 0 {
        "sunday"
    } else if low.contains("tuesday") && !low.contains("and") && rng.gen_range(3) != 0 {
        "tuesday"
    } else if low.contains("saturday") && !low.contains("and") && rng.gen_range(3) != 0 {
        "saturday"
    } else if rng.gen_range(2) == 0 {
        "today"
    } else {
        "tomorrow"
    }
}

fn is_count_tmpl(text: &str) -> bool {
    let low = text.to_ascii_lowercase();
    low.contains("how many")
        || low.contains("count")
        || low.contains("tally")
        || low.contains("number of")
        || low.contains("total")
}

fn random_anchor(rng: &mut SeededRng) -> Date {
    const CROSSINGS: &[(i16, i8, i8)] = &[
        (2025, 1, 2),
        (2025, 1, 31),
        (2025, 3, 1),
        (2025, 12, 21),
        (2025, 12, 28),
        (2025, 12, 31),
        (2026, 1, 1),
        (2026, 1, 3),
        (2026, 2, 28),
        (2026, 3, 31),
        (2026, 6, 15),
        (2026, 9, 30),
        (2026, 11, 30),
        (2026, 12, 22),
        (2026, 12, 26),
        (2026, 12, 30),
        (2026, 12, 31),
        (2027, 1, 1),
        (2027, 1, 4),
        (2027, 2, 14),
    ];
    if rng.gen_range(5) == 0 {
        let (y, m, d) = CROSSINGS[rng.gen_range(CROSSINGS.len())];
        return Date::new(y, m, d).unwrap_or_else(|_| Date::constant(2026, 6, 15));
    }
    let offset = rng.gen_range(820) as i64;
    Date::constant(2025, 1, 1)
        .checked_add(Span::new().days(offset))
        .unwrap_or_else(|_| Date::constant(2026, 6, 15))
}

fn is_interrogative_lead(low: &str) -> bool {
    let first = low
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim_end_matches([',', '.', ':', '!', '?']);
    matches!(
        first,
        "what"
            | "who"
            | "when"
            | "where"
            | "which"
            | "how"
            | "why"
            | "did"
            | "didn't"
            | "do"
            | "don't"
            | "does"
            | "doesn't"
            | "is"
            | "isn't"
            | "are"
            | "aren't"
            | "am"
            | "can"
            | "can't"
            | "could"
            | "couldn't"
            | "will"
            | "won't"
            | "would"
            | "wouldn't"
            | "have"
            | "haven't"
            | "has"
            | "hasn't"
            | "any"
            | "was"
            | "were"
            | "what's"
            | "who's"
            | "when's"
            | "where's"
            | "how's"
            | "what'd"
            | "who'd"
            | "when'd"
            | "where'd"
            | "how'd"
            | "what\u{2019}s"
            | "who\u{2019}s"
            | "when\u{2019}s"
            | "where\u{2019}s"
            | "how\u{2019}s"
    ) || [
        ", what ",
        ", who ",
        ", when ",
        ", where ",
        ", which ",
        ", how ",
        ", is ",
        ", are ",
        ", did ",
        ", do ",
        ", does ",
        ", can ",
        ", could ",
        ", any ",
        ", should i ",
        ", will i ",
    ]
    .iter()
    .any(|pat| low.contains(pat))
}

fn is_short_elliptical_read(low: &str) -> bool {
    let words: Vec<&str> = low.split_whitespace().collect();
    if !(2..=5).contains(&words.len()) {
        return false;
    }
    let first = words[0].trim_end_matches([',', '.', ':', '!', '?']);
    if first.is_empty()
        || !first
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic())
    {
        return false;
    }
    if low.contains(['+', '*', '=', '/', ':', '\u{2014}'])
        || low.contains("->")
        || low.contains('%')
    {
        return false;
    }
    !matches!(
        first,
        "show"
            | "list"
            | "pull"
            | "give"
            | "find"
            | "get"
            | "check"
            | "open"
            | "display"
            | "fetch"
            | "grab"
            | "bring"
            | "read"
            | "look"
            | "search"
            | "count"
            | "sum"
            | "calculate"
            | "compute"
            | "work"
            | "add"
            | "tot"
            | "sort"
            | "compare"
            | "rank"
            | "peek"
            | "browse"
            | "retrieve"
            | "state"
            | "kindly"
            | "please"
            | "tell"
            | "run"
            | "multiply"
            | "times"
            | "divide"
            | "split"
            | "convert"
            | "translate"
            | "flip"
            | "switch"
            | "now"
            | "instead"
            | "undo"
            | "stick"
            | "put"
            | "drop"
            | "set"
            | "log"
            | "save"
            | "record"
            | "book"
            | "move"
            | "shift"
            | "cancel"
            | "delete"
            | "remove"
            | "fix"
            | "change"
            | "update"
            | "edit"
            | "mark"
            | "star"
            | "archive"
            | "trash"
            | "tag"
            | "rename"
            | "note"
            | "jot"
            | "write"
            | "draft"
            | "compose"
            | "explain"
            | "help"
            | "try"
            | "trying"
            | "curious"
            | "wonder"
            | "wondering"
            | "need"
            | "want"
            | "looking"
            | "checking"
            | "just"
            | "got"
            | "let"
            | "make"
            | "join"
            | "scale"
            | "tally"
            | "plus"
            | "product"
            | "min"
            | "max"
            | "top"
            | "bottom"
            | "highest"
            | "lowest"
            | "peak"
            | "dip"
            | "trough"
            | "avg"
            | "daily"
            | "status"
            | "blanking"
            | "lost"
            | "forgot"
            | "overdue"
            | "burn"
            | "current"
            | "date"
            | "today's"
            | "pros"
            | "cons"
            | "summary"
            | "overview"
            | "report"
            | "lookup"
            | "previous"
            | "hey"
            | "hi"
            | "hello"
            | "ok"
            | "okay"
            | "thanks"
            | "thank"
            | "cheers"
            | "sure"
            | "yep"
            | "yes"
            | "no"
            | "more"
            | "never"
            | "stop"
            | "nope"
    )
}

fn format_case_style(
    text: &str,
    is_read_calc_chat: bool,
    allow_short_read_q: bool,
    is_write: bool,
    keep_q: bool,
    rng: &mut SeededRng,
) -> String {
    let mut out = text.trim().to_owned();
    while out.ends_with(['.', '!']) {
        out.pop();
    }
    let has_q = out.ends_with('?');
    if keep_q {
        if !has_q {
            out.push('?');
        }
    } else if !has_q {
        let low = out.to_ascii_lowercase();
        let polite_write = is_write
            && (low.starts_with("can you ")
                || low.starts_with("could you ")
                || low.starts_with("would you ")
                || low.starts_with("will you ")
                || low.starts_with("mind ")
                || low.contains(", can you ")
                || low.contains(", could you "));
        if (is_read_calc_chat && is_interrogative_lead(&low))
            || polite_write
            || (allow_short_read_q && is_short_elliptical_read(&low) && rng.gen_range(2) == 0)
        {
            out.push('?');
        }
    }
    match rng.gen_range(10) {
        0..=4 => out.to_ascii_lowercase(),
        5..=8 => {
            let mut chars = out.chars();
            match chars.next() {
                None => out,
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
            }
        }
        _ => out,
    }
}

fn resolve_target_ir(spec: &TargetSpec, matches: &[VaultMatch]) -> Result<String, String> {
    match spec {
        TargetSpec::Fixed(s) => Ok(s.clone()),
        TargetSpec::Do { op, args } => {
            let call = writes::emit_call(op, args, matches)?;
            Ok(format!("do({call})"))
        }
        TargetSpec::MultiDo(steps) => {
            let mut calls = Vec::with_capacity(steps.len());
            for step in steps {
                calls.push(writes::emit_call(step.op, &step.args, matches)?);
            }
            Ok(format!("do({})", calls.join(", ")))
        }
        TargetSpec::SelectMatch {
            table,
            cols,
            kind,
            item,
            template,
            fallback_ref_in_text,
        } => {
            let pred = if let Some(h) = SeededWorld::find_match_handle(matches, kind, item) {
                template.replace("{h}", h)
            } else if let Some(name) = fallback_ref_in_text {
                template.replace("{h}", &sq(name))
            } else {
                return Err("unresolved_select_match".to_owned());
            };
            Ok(select_where(cols, table, &pred))
        }
    }
}

fn remap_match_handles(ir: &str, remap: &BTreeMap<String, String>) -> String {
    let bytes = ir.as_bytes();
    let mut out = String::with_capacity(ir.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'@'
            && i + 2 < bytes.len()
            && bytes[i + 1] == b'm'
            && bytes[i + 2].is_ascii_digit()
        {
            let mut end = i + 3;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            let key = &ir[i..end];
            if let Some(new_h) = remap.get(key) {
                out.push_str(new_h);
            } else {
                out.push_str(key);
            }
            i = end;
        } else {
            let ch = ir[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn jaccard_tokens(s: &str) -> BTreeSet<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_ascii_lowercase)
        .collect()
}

fn high_jaccard(a: &BTreeSet<String>, b: &BTreeSet<String>) -> bool {
    if a.len() < 4 || b.len() < 4 {
        return false;
    }
    let inter = a.intersection(b).count();
    let union = a.union(b).count();
    union > 0 && inter * 100 >= union * 85
}

pub(crate) struct Exclusions<'a> {
    prompts: &'a BTreeSet<String>,
    tokens: Vec<BTreeSet<String>>,
    index: BTreeMap<String, Vec<usize>>,
}

impl<'a> Exclusions<'a> {
    pub(crate) fn new(prompts: &'a BTreeSet<String>) -> Self {
        let tokens: Vec<_> = prompts
            .iter()
            .map(|prompt| jaccard_tokens(prompt))
            .filter(|ws| ws.len() >= 4)
            .collect();
        let mut index: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (idx, words) in tokens.iter().enumerate() {
            for word in words {
                index.entry(word.clone()).or_default().push(idx);
            }
        }
        Self {
            prompts,
            tokens,
            index,
        }
    }

    pub(crate) fn contains(&self, normalized: &str) -> bool {
        self.matches(
            normalized,
            &canonical_prompt_stem(normalized),
            &jaccard_tokens(normalized),
        )
    }

    fn matches(&self, norm: &str, stem: &str, words: &BTreeSet<String>) -> bool {
        if self.prompts.contains(norm) || (!stem.is_empty() && self.prompts.contains(stem)) {
            return true;
        }
        if words.len() < 4 {
            return false;
        }
        let mut checked = BTreeSet::new();
        let mut tokens: Vec<_> = words.iter().collect();
        tokens.sort_by_key(|token| self.index.get(*token).map_or(0, Vec::len));
        tokens
            .into_iter()
            .take(words.len() * 15 / 100 + 1)
            .filter_map(|token| self.index.get(token))
            .flatten()
            .any(|&i| checked.insert(i) && high_jaccard(words, &self.tokens[i]))
    }
}

fn both_twins_visible(world: &SeededWorld, matches: &[VaultMatch]) -> bool {
    let (Some(a), Some(b)) = (
        world.entities.by_key.get(&world.spec.twin_a_key),
        world.entities.by_key.get(&world.spec.twin_b_key),
    ) else {
        return false;
    };
    let has_a = matches
        .iter()
        .any(|m| m.kind == "person" && m.entity_id == a.id);
    let has_b = matches
        .iter()
        .any(|m| m.kind == "person" && m.entity_id == b.id);
    has_a && has_b
}

fn guard_ok(
    is_train: bool,
    tag: &str,
    target_ir: &str,
    status: Option<&str>,
    pending_some: bool,
) -> bool {
    if is_train && tag == "chat_trivia_offline_boundary" {
        return target_ir == "CHAT()" && status == Some("chat_offline_scope") && !pending_some;
    }
    if target_ir == "CLARIFY()" {
        return matches!(status, Some("model_clarify"));
    }
    if target_ir.starts_with("OPEN(") {
        return matches!(status, Some("passed") | Some("locker_boundary"));
    }
    if target_ir == "CHAT()" {
        return matches!(
            status,
            Some("passed")
                | Some("chat_followup")
                | Some("chat_live_boundary")
                | Some("chat_offline_scope")
        );
    }
    if target_ir.starts_with("EVAL ") || target_ir.starts_with("$1 = ") {
        return matches!(status, Some("passed") | Some("calculation"));
    }
    if target_ir.starts_with("do(") {
        let allow_choice = matches!(
            tag,
            "twin_write" | "ambiguous_payment_edit" | "ambiguous_event_cancel"
        );
        return (status == Some("passed") || (allow_choice && status == Some("choice_clarify")))
            && pending_some;
    }
    if target_ir.starts_with(SELECT_PREFIX) {
        return status == Some("passed");
    }
    status == Some("passed")
}

fn s11_card_set(
    split: Split,
    idx: usize,
    rng: &mut SeededRng,
) -> Result<(String, ActionCard, String), String> {
    match idx % 8 {
        0 => {
            let devs: &[&str] = match split {
                Split::Train => &[
                    "Pixel 9",
                    "iPad Air",
                    "Kindle Paperwhite",
                    "ThinkPad X1",
                    "Watch Ultra",
                ],
                Split::Val => &["Surface Laptop", "Kobo Libra"],
                Split::Test => &["MacBook Air", "Garmin Fenix"],
            };
            let dev = devs[rng.gen_range(devs.len())];
            let pct = 60 + rng.gen_range(40);
            let mode = if rng.gen_range(2) == 0 {
                "fast"
            } else {
                "standard"
            };
            let card = ActionCard {
                op: "device.log_charge".to_owned(),
                app: "devices".to_owned(),
                command: "device.log_charge".to_owned(),
                gloss: "log device battery charge".to_owned(),
                destructive: false,
                fields: vec![
                    FieldCard {
                        name: "device_id".to_owned(),
                        field_type: FieldType::EntityRef,
                        required: true,
                        cue: None,
                    },
                    FieldCard {
                        name: "mode".to_owned(),
                        field_type: FieldType::Enum(vec!["fast".into(), "standard".into()]),
                        required: true,
                        cue: None,
                    },
                    FieldCard {
                        name: "percent".to_owned(),
                        field_type: FieldType::Number,
                        required: false,
                        cue: None,
                    },
                ],
            };
            let text = match split {
                Split::Train => format!("log {mode} charge on {dev} up to {pct}%"),
                Split::Val => format!("record {dev} {mode} charged to {pct}%"),
                Split::Test => format!("save {mode} charging session for {dev} at {pct}%"),
            };
            synthetic(
                text,
                card,
                [
                    ("device_id", format!("ref({})", sq(dev))),
                    ("mode", mode.to_string()),
                    ("percent", pct.to_string()),
                ],
            )
        }
        1 => {
            let subs: &[&str] = match split {
                Split::Train => &["Cloud Drive", "Music Plus", "Domain Plan", "Backup Pro"],
                Split::Val => &["Photo Vault", "News Weekly"],
                Split::Test => &["Reader Pass", "Map Sync"],
            };
            let sub = subs[rng.gen_range(subs.len())];
            let cycle = if rng.gen_range(2) == 0 {
                "annual"
            } else {
                "monthly"
            };
            let fee = 12 + rng.gen_range(120);
            let card = ActionCard {
                op: "subscription.renew".to_owned(),
                app: "bills".to_owned(),
                command: "subscription.renew".to_owned(),
                gloss: "renew subscription plan".to_owned(),
                destructive: false,
                fields: vec![
                    FieldCard {
                        name: "sub_id".to_owned(),
                        field_type: FieldType::EntityRef,
                        required: true,
                        cue: None,
                    },
                    FieldCard {
                        name: "cycle".to_owned(),
                        field_type: FieldType::Enum(vec!["monthly".into(), "annual".into()]),
                        required: true,
                        cue: None,
                    },
                    FieldCard {
                        name: "fee".to_owned(),
                        field_type: FieldType::Money,
                        required: false,
                        cue: None,
                    },
                ],
            };
            let text = match split {
                Split::Train => format!("renew {sub} on the {cycle} plan for ${fee}"),
                Split::Val => format!("extend {sub} subscription ({cycle}) at ${fee}"),
                Split::Test => format!("roll over {sub} {cycle} renewal for ${fee}"),
            };
            synthetic(
                text,
                card,
                [
                    ("sub_id", format!("ref({})", sq(sub))),
                    ("cycle", cycle.to_string()),
                    ("fee", fee.to_string()),
                ],
            )
        }
        2 => {
            let cars: &[&str] = match split {
                Split::Train => &["Honda Civic", "Toyota Corolla", "Kia Niro", "Volvo XC60"],
                Split::Val => &["Subaru Outback", "Mazda CX5"],
                Split::Test => &["Hyundai Creta", "Skoda Kushaq"],
            };
            let car = cars[rng.gen_range(cars.len())];
            let (svc_nat, svc) = if rng.gen_range(2) == 0 {
                ("oil change", "oil_change")
            } else {
                ("tire rotation", "tire_rotation")
            };
            let miles = 18000 + rng.gen_range(45000);
            let cost = 55 + rng.gen_range(180);
            let card = ActionCard {
                op: "vehicle.log_service".to_owned(),
                app: "vehicle".to_owned(),
                command: "vehicle.log_service".to_owned(),
                gloss: "log car service maintenance".to_owned(),
                destructive: false,
                fields: vec![
                    FieldCard {
                        name: "vehicle_id".to_owned(),
                        field_type: FieldType::EntityRef,
                        required: true,
                        cue: None,
                    },
                    FieldCard {
                        name: "service".to_owned(),
                        field_type: FieldType::Enum(vec![
                            "oil_change".into(),
                            "tire_rotation".into(),
                            "inspection".into(),
                        ]),
                        required: true,
                        cue: None,
                    },
                    FieldCard {
                        name: "cost".to_owned(),
                        field_type: FieldType::Money,
                        required: false,
                        cue: None,
                    },
                    FieldCard {
                        name: "mileage".to_owned(),
                        field_type: FieldType::Number,
                        required: false,
                        cue: None,
                    },
                    FieldCard {
                        name: "date".to_owned(),
                        field_type: FieldType::Date,
                        required: false,
                        cue: None,
                    },
                ],
            };
            let text = match split {
                Split::Train => {
                    format!("got an {svc_nat} on the {car} today for ${cost} at {miles} miles")
                }
                Split::Val => format!("log {car} {svc_nat} today, ${cost}, odometer {miles}"),
                Split::Test => {
                    format!("record {svc_nat} for {car} today costing ${cost} at {miles}")
                }
            };
            synthetic(
                text,
                card,
                [
                    ("vehicle_id", format!("ref({})", sq(car))),
                    ("service", svc.to_string()),
                    ("cost", cost.to_string()),
                    ("mileage", miles.to_string()),
                    ("date", "at('today')".to_owned()),
                ],
            )
        }
        3 => {
            let pets: &[&str] = match split {
                Split::Train => &[
                    "Milo", "Bella", "Otis", "Nala", "Bruno", "Lola", "Simba", "Kiki",
                ],
                Split::Val => &["Juniper", "Biscuit", "Clover", "Maple", "Waffles", "Hazel"],
                Split::Test => &["Pepper", "Mochi", "Bramble", "Olive", "Toby", "Poppy"],
            };
            let pet = pets[rng.gen_range(pets.len())];
            let (med_nat, med) = match rng.gen_range(3) {
                0 => ("flea tablet", "flea"),
                1 => ("heartworm chew", "heartworm"),
                _ => ("vaccine shot", "vaccine"),
            };
            let (when_txt, when_ir) = if rng.gen_range(2) == 0 {
                ("today", "today")
            } else {
                ("yesterday", "yesterday")
            };
            let card = ActionCard {
                op: "pet_care.log_dose".to_owned(),
                app: "pet_care".to_owned(),
                command: "pet_care.log_dose".to_owned(),
                gloss: "log pet medication dose".to_owned(),
                destructive: false,
                fields: vec![
                    FieldCard {
                        name: "pet_id".to_owned(),
                        field_type: FieldType::EntityRef,
                        required: true,
                        cue: None,
                    },
                    FieldCard {
                        name: "med".to_owned(),
                        field_type: FieldType::Enum(vec![
                            "flea".into(),
                            "heartworm".into(),
                            "vaccine".into(),
                        ]),
                        required: true,
                        cue: None,
                    },
                    FieldCard {
                        name: "given_on".to_owned(),
                        field_type: FieldType::Date,
                        required: false,
                        cue: None,
                    },
                ],
            };
            let text = match split {
                Split::Train => match rng.gen_range(5) {
                    0 => format!("gave {pet} a {med_nat} {when_txt}"),
                    1 => format!("just gave {pet} their {med_nat} {when_txt}"),
                    2 => format!("put down {pet}'s {med_nat} for {when_txt}"),
                    3 => format!("mark {pet} as having had the {med_nat} {when_txt}"),
                    _ => format!("{pet} took a {med_nat} {when_txt}"),
                },
                Split::Val => match rng.gen_range(4) {
                    0 => format!("log {med_nat} given to {pet} {when_txt}"),
                    1 => format!("save {pet}'s {med_nat} from {when_txt}"),
                    2 => format!("add {pet} {med_nat} entry for {when_txt}"),
                    _ => format!("note {pet} got {med_nat} {when_txt}"),
                },
                Split::Test => match rng.gen_range(4) {
                    0 => format!("record {pet}'s {med_nat} dose {when_txt}"),
                    1 => format!("enter {med_nat} dose for {pet} {when_txt}"),
                    2 => format!("track {pet} receiving {med_nat} {when_txt}"),
                    _ => format!("{pet} finished {med_nat} dose {when_txt}"),
                },
            };
            synthetic(
                text,
                card,
                [
                    ("pet_id", format!("ref({})", sq(pet))),
                    ("med", med.to_string()),
                    ("given_on", format!("at('{when_ir}')")),
                ],
            )
        }
        4 => {
            let plants: &[&str] = match split {
                Split::Train => &["Monstera", "Fiddle Leaf", "Boston Fern", "Snake Plant"],
                Split::Val => &["String of Pearls", "Sage Pot"],
                Split::Test => &["Areca Palm", "Curry Leaf"],
            };
            let plant = plants[rng.gen_range(plants.len())];
            let care = if rng.gen_range(2) == 0 {
                "water"
            } else {
                "mist"
            };
            let card = ActionCard {
                op: "plant.log_care".to_owned(),
                app: "plants".to_owned(),
                command: "plant.log_care".to_owned(),
                gloss: "log watering or misting a plant".to_owned(),
                destructive: false,
                fields: vec![
                    FieldCard {
                        name: "plant_id".to_owned(),
                        field_type: FieldType::EntityRef,
                        required: true,
                        cue: None,
                    },
                    FieldCard {
                        name: "care".to_owned(),
                        field_type: FieldType::Enum(vec![
                            "water".into(),
                            "mist".into(),
                            "fertilize".into(),
                        ]),
                        required: true,
                        cue: None,
                    },
                    FieldCard {
                        name: "on".to_owned(),
                        field_type: FieldType::Date,
                        required: false,
                        cue: None,
                    },
                ],
            };
            let text = match split {
                Split::Train => format!("remember i did {care} on the {plant} today"),
                Split::Val => format!("log plant {care} for {plant} today"),
                Split::Test => format!("mark {plant} {care} done today"),
            };
            synthetic(
                text,
                card,
                [
                    ("plant_id", format!("ref({})", sq(plant))),
                    ("care", care.to_string()),
                    ("on", "at('today')".to_owned()),
                ],
            )
        }
        5 => {
            let books: &[&str] = match split {
                Split::Train => &["Pachinko", "Dune", "Siddhartha", "Piranesi"],
                Split::Val => &["Middlemarch", "Braiding Sweetgrass"],
                Split::Test => &["Solar Bones", "Malgudi Days"],
            };
            let book = books[rng.gen_range(books.len())];
            let pages = 25 + rng.gen_range(320);
            let card = ActionCard {
                op: "book.log_pages".to_owned(),
                app: "reading".to_owned(),
                command: "book.log_pages".to_owned(),
                gloss: "log reading progress in pages".to_owned(),
                destructive: false,
                fields: vec![
                    FieldCard {
                        name: "book_id".to_owned(),
                        field_type: FieldType::EntityRef,
                        required: true,
                        cue: None,
                    },
                    FieldCard {
                        name: "pages".to_owned(),
                        field_type: FieldType::Number,
                        required: true,
                        cue: None,
                    },
                    FieldCard {
                        name: "on".to_owned(),
                        field_type: FieldType::Date,
                        required: false,
                        cue: None,
                    },
                ],
            };
            let text = match split {
                Split::Train => format!("read up to page {pages} in {book} today"),
                Split::Val => format!("update {book} progress to {pages} pages today"),
                Split::Test => format!("log {pages} pages finished in {book} today"),
            };
            synthetic(
                text,
                card,
                [
                    ("book_id", format!("ref({})", sq(book))),
                    ("pages", pages.to_string()),
                    ("on", "at('today')".to_owned()),
                ],
            )
        }
        6 => {
            let beans: &[&str] = match split {
                Split::Train => &["Chikmagalur Washed", "Ethiopia Guji", "Kenya Nyeri"],
                Split::Val => &["Colombia Huila"],
                Split::Test => &["Ratnagiri Natural"],
            };
            let bean = beans[rng.gen_range(beans.len())];
            let mode = if rng.gen_range(2) == 0 {
                "espresso"
            } else {
                "pourover"
            };
            let card = ActionCard {
                op: "coffee.log_brew".to_owned(),
                app: "coffee".to_owned(),
                command: "coffee.log_brew".to_owned(),
                gloss: "log coffee brew recipe".to_owned(),
                destructive: false,
                fields: vec![
                    FieldCard {
                        name: "name".to_owned(),
                        field_type: FieldType::Text,
                        required: true,
                        cue: None,
                    },
                    FieldCard {
                        name: "mode".to_owned(),
                        field_type: FieldType::Enum(vec![
                            "espresso".into(),
                            "pourover".into(),
                            "aeropress".into(),
                        ]),
                        required: true,
                        cue: None,
                    },
                ],
            };
            let text = match split {
                Split::Train => format!("log an {mode} brew with {bean}"),
                Split::Val => format!("record {bean} brewed as {mode}"),
                Split::Test => format!("save {mode} dial-in for {bean}"),
            };
            synthetic(text, card, [("name", sq(bean)), ("mode", mode.to_string())])
        }
        _ => {
            let pkgs: &[&str] = match split {
                Split::Train => &[
                    "Keyboard kit",
                    "Running shoes",
                    "Cast iron pan",
                    "Desk lamp",
                ],
                Split::Val => &["Kiln gloves", "Garden shears"],
                Split::Test => &["Dry bag", "Spice grinder"],
            };
            let pkg = pkgs[rng.gen_range(pkgs.len())];
            let status = if rng.gen_range(2) == 0 {
                "shipped"
            } else {
                "delivered"
            };
            let card = ActionCard {
                op: "package.track".to_owned(),
                app: "parcels".to_owned(),
                command: "package.track".to_owned(),
                gloss: "update parcel delivery status".to_owned(),
                destructive: false,
                fields: vec![
                    FieldCard {
                        name: "name".to_owned(),
                        field_type: FieldType::Text,
                        required: true,
                        cue: None,
                    },
                    FieldCard {
                        name: "status".to_owned(),
                        field_type: FieldType::Enum(vec![
                            "shipped".into(),
                            "transit".into(),
                            "delivered".into(),
                        ]),
                        required: true,
                        cue: None,
                    },
                ],
            };
            let text = match split {
                Split::Train => format!("mark my {pkg} parcel as {status}"),
                Split::Val => format!("update {pkg} shipment status to {status}"),
                Split::Test => format!("set {pkg} package status {status}"),
            };
            synthetic(
                text,
                card,
                [("name", sq(pkg)), ("status", status.to_string())],
            )
        }
    }
}

#[allow(clippy::cognitive_complexity)]
pub fn generate_split(
    split: Split,
    schema: &AssistSchema,
    master_seed: u64,
    forbidden_prompts: &BTreeSet<String>,
    smoke: bool,
) -> Result<Vec<DatasetRecord>, String> {
    const EVALUATION_SEED: u64 = 46;
    let seed = match split {
        Split::Train => master_seed ^ 0x30A1_0001,
        Split::Val => EVALUATION_SEED ^ 0x30A1_0002,
        Split::Test => EVALUATION_SEED ^ 0x30A1_0003,
    };
    let mut rng = SeededRng::new(seed);
    let is_train = matches!(split, Split::Train);
    let bank = corpus::bank();
    let world_indices: Vec<usize> = world_indices_for(split, smoke);

    let new_tasks = match split {
        Split::Train => NEW_TASKS_TRAIN,
        Split::Val => NEW_TASKS_VAL,
        Split::Test => NEW_TASKS_TEST,
    };
    let new_events = match split {
        Split::Train => NEW_EVENTS_TRAIN,
        Split::Val => NEW_EVENTS_VAL,
        Split::Test => NEW_EVENTS_TEST,
    };
    let new_people = match split {
        Split::Train => NEW_PEOPLE_TRAIN,
        Split::Val => NEW_PEOPLE_VAL,
        Split::Test => NEW_PEOPLE_TEST,
    };
    let new_places = match split {
        Split::Train => NEW_PLACES_TRAIN,
        Split::Val => NEW_PLACES_VAL,
        Split::Test => NEW_PLACES_TEST,
    };
    let new_notes = match split {
        Split::Train => NEW_NOTES_TRAIN,
        Split::Val => NEW_NOTES_VAL,
        Split::Test => NEW_NOTES_TEST,
    };
    let draft_topics = match split {
        Split::Train => DRAFT_TOPICS_TRAIN,
        Split::Val => DRAFT_TOPICS_VAL,
        Split::Test => DRAFT_TOPICS_TEST,
    };
    let howtos = match split {
        Split::Train => HOWTO_TRAIN,
        Split::Val => HOWTO_VAL,
        Split::Test => HOWTO_TEST,
    };
    let knowledge = match split {
        Split::Train => KNOWLEDGE_TRAIN,
        Split::Val => KNOWLEDGE_VAL,
        Split::Test => KNOWLEDGE_TEST,
    };
    let chat_cities = match split {
        Split::Train => CHAT_CITIES_TRAIN,
        Split::Val => CHAT_CITIES_VAL,
        Split::Test => CHAT_CITIES_TEST,
    };

    let n_threads = std::thread::available_parallelism()
        .map_or(2, usize::from)
        .clamp(1, 12);
    let worlds: Vec<SeededWorld> = if !smoke && world_indices.len() > 1 && n_threads > 1 {
        let slots: Vec<std::sync::Mutex<Option<Result<SeededWorld, String>>>> = (0..world_indices
            .len())
            .map(|_| std::sync::Mutex::new(None))
            .collect();
        let next = std::sync::atomic::AtomicUsize::new(0);
        let workers = n_threads.min(world_indices.len());
        std::thread::scope(|s| {
            for _ in 0..workers {
                s.spawn(|| {
                    loop {
                        let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if idx >= world_indices.len() {
                            break;
                        }
                        let res = seed_world(world_indices[idx]);
                        *slots[idx].lock().unwrap() = Some(res);
                    }
                });
            }
        });
        let mut out = Vec::with_capacity(world_indices.len());
        for slot in slots {
            out.push(slot.into_inner().unwrap().unwrap()?);
        }
        out
    } else {
        let mut out = Vec::with_capacity(world_indices.len());
        for &wi in &world_indices {
            out.push(seed_world(wi)?);
        }
        out
    };
    let base_train_positions: Vec<usize> = worlds
        .iter()
        .enumerate()
        .filter(|(_, w)| !w.spec.is_procedural)
        .map(|(i, _)| i)
        .collect();

    let append_before_punct = |text: &str, suffix: &str| -> String {
        let trimmed = text.trim_end();
        if let Some(last) = trimmed.chars().last()
            && matches!(last, '?' | '.' | '!')
        {
            let head = &trimmed[..trimmed.len() - last.len_utf8()];
            format!("{head} {suffix}{last}")
        } else {
            format!("{trimmed} {suffix}")
        }
    };

    let mut candidates = Vec::new();
    let rc = |tr: usize, ev: usize| {
        if smoke {
            8usize
        } else if is_train {
            (tr * 78 / 100).max(1)
        } else {
            (ev * 115 / 100).max(1)
        }
    };
    let pick_w = |rng: &mut SeededRng| rng.gen_range(worlds.len());

    let push_s = |out: &mut Vec<Candidate>,
                  rng: &mut SeededRng,
                  slice: Slice,
                  wi: usize,
                  text: String,
                  target: TargetSpec,
                  tag: &'static str| {
        out.push(sample(rng, slice, wi, text, target, tag));
    };

    let push_rep = |out: &mut Vec<Candidate>,
                    rng: &mut SeededRng,
                    slice: Slice,
                    wi: usize,
                    text: String,
                    target: TargetSpec,
                    allow_typo: bool,
                    tag: &'static str| {
        out.push(Candidate {
            allow_repeat_text: true,
            allow_typo,
            pair: None,
            ..sample(rng, slice, wi, text, target, tag)
        });
    };

    for _ in 0..rc(25, 5) {
        let wi = pick_w(&mut rng);
        let t = *pick(new_tasks, &mut rng);
        let text = fill(
            pick_tmpl(bank, "task_add_plain", split, &mut rng),
            &[("t", t)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "task.add",
                args: vec![ArgSpec::Raw("title", sq(t))],
            },
            "task.add",
        );
    }

    for _ in 0..rc(30, 6) {
        let wi = pick_w(&mut rng);
        let t = *pick(new_tasks, &mut rng);
        let (when_txt, when_ir) = if rng.gen_range(5) == 0 {
            let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
            let day = 1 + rng.gen_range(28);
            month_day_surface(m_disp, m_canon, day, &mut rng)
        } else {
            let (a, b) = *pick(WRITE_REL_WHENS, &mut rng);
            (a.to_owned(), b.to_owned())
        };
        let text = fill(
            pick_tmpl(bank, "task_add_due", split, &mut rng),
            &[("t", t), ("when", when_txt.as_str())],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "task.add",
                args: vec![
                    ArgSpec::Raw("title", sq(t)),
                    ArgSpec::Raw("due", format!("at('{when_ir}')")),
                ],
            },
            "task.add",
        );
    }

    for _ in 0..rc(70, 7) {
        let wi = pick_w(&mut rng);
        let t = *pick(new_tasks, &mut rng);
        let tmpl = pick_tmpl(bank, "task_add_in_hours", split, &mut rng);
        let (num, unit) = if tmpl.contains("min") {
            (*pick(&[15usize, 30, 45], &mut rng), "minutes")
        } else {
            (*pick(&[1usize, 2, 3, 4, 5], &mut rng), "hours")
        };
        let text = fill(tmpl, &[("t", t), ("n", &num.to_string())]);
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Do {
                op: "task.add",
                args: vec![
                    ArgSpec::Raw("title", sq(t)),
                    ArgSpec::Raw("due", format!("at('in {num} {unit}')")),
                ],
            },
            "task.add_in_hours",
        );
    }

    for _ in 0..rc(25, 5) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let t = *pick(new_tasks, &mut rng);
        let list_item = w.entities.list_ids[rng.gen_range(w.entities.list_ids.len())].clone();
        let text = fill(
            pick_tmpl(bank, "task_add_list", split, &mut rng),
            &[("t", t), ("list", &list_item.title)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "task.add",
                args: vec![
                    ArgSpec::Raw("title", sq(t)),
                    ArgSpec::ListRef {
                        field: "parent_id",
                        kind: "task_list",
                        item: list_item.clone(),
                        fallback_name: list_item.title,
                    },
                ],
            },
            "task.add",
        );
    }

    for _ in 0..rc(20, 4) {
        let wi = pick_w(&mut rng);
        let t = *pick(new_tasks, &mut rng);
        let tmpl = pick_tmpl(bank, "task_add_prio", split, &mut rng);
        let prio = if tmpl.contains("low") { "low" } else { "high" };
        let (when_txt, when_ir) = *pick(REL_WHENS, &mut rng);
        let text = fill(tmpl, &[("t", t), ("when", when_txt)]);
        let mut args = vec![
            ArgSpec::Raw("title", sq(t)),
            ArgSpec::Raw(
                "priority",
                centraid_domain::apps::reminders::Priority::named(prio)
                    .expect("named priority")
                    .value()
                    .to_string(),
            ),
        ];
        if tmpl.contains("{when}") {
            args.push(ArgSpec::Raw("due", format!("at('{when_ir}')")));
        }
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "task.add",
                args,
            },
            "task.add",
        );
    }

    for _ in 0..rc(135, 13) {
        let wi = pick_w(&mut rng);
        let t = *pick(new_tasks, &mut rng);
        let (freq_phrase, rule) = *pick(REPEAT_RULES, &mut rng);
        let (tm_txt, tm_ir) = *pick(TIMES, &mut rng);
        let base_day = repeat_due_base(freq_phrase, &mut rng);
        let tmpl = pick_tmpl(bank, "task_add_repeat", split, &mut rng);
        let text = fill(
            tmpl,
            &[("t", t), ("freq_phrase", freq_phrase), ("time", tm_txt)],
        );
        let due_lit = if tmpl.contains("{time}") {
            format!("at('{base_day} {tm_ir}')")
        } else {
            format!("at('{base_day}')")
        };
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Do {
                op: "task.add",
                args: vec![
                    ArgSpec::Raw("title", sq(t)),
                    ArgSpec::Raw("due", due_lit),
                    ArgSpec::Raw("rule", sq(rule)),
                ],
            },
            true,
            "task.add_repeat",
        );
    }

    for _ in 0..rc(60, 7) {
        let wi = pick_w(&mut rng);
        let t = *pick(TRAP_TASKS, &mut rng);
        let (when_txt, when_ir) = *pick(WRITE_REL_WHENS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "task_add_trap_nonrepeat", split, &mut rng),
            &[("t", t), ("when", when_txt)],
        );
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Do {
                op: "task.add",
                args: vec![
                    ArgSpec::Raw("title", sq(t)),
                    ArgSpec::Raw("due", format!("at('{when_ir}')")),
                ],
            },
            true,
            "task.add_trap",
        );
    }

    for (op, fam, done_filter, cnt_tr, cnt_ev) in [
        ("task.complete", "task_complete", false, 140, 12),
        ("task.reopen", "task_reopen", true, 95, 9),
        ("task.cancel", "task_cancel", false, 240, 15),
    ] {
        for _ in 0..rc(cnt_tr, cnt_ev) {
            let wi = pick_w(&mut rng);
            let w = &worlds[wi];
            let (item, raw_title) =
                if !done_filter && !w.entities.bg_task_ids.is_empty() && rng.gen_range(3) == 0 {
                    let it =
                        w.entities.bg_task_ids[rng.gen_range(w.entities.bg_task_ids.len())].clone();
                    let t = it.title.clone();
                    (it, t)
                } else {
                    let pool: Vec<_> = w
                        .spec
                        .tasks
                        .iter()
                        .filter(|t| t.done == done_filter && !t.trashed)
                        .collect();
                    if pool.is_empty() {
                        continue;
                    }
                    let tk = pool[rng.gen_range(pool.len())];
                    let Some(it) = w.entities.by_key.get(&tk.key).cloned() else {
                        continue;
                    };
                    (it, tk.title.clone())
                };
            let surface = partial_ref(&raw_title, &mut rng, is_train);
            let text = fill(
                pick_tmpl(bank, fam, split, &mut rng),
                &[("t", &surface), ("item_ref", &surface)],
            );
            push_s(
                &mut candidates,
                &mut rng,
                Slice::S4,
                wi,
                text,
                TargetSpec::Do {
                    op,
                    args: vec![ArgSpec::EntityRef {
                        field: "id",
                        kind: "task",
                        item,
                        fallback_name: Some(surface),
                    }],
                },
                op,
            );
        }
    }

    for tr_idx in 0..rc(265, 16) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let (kind, item, raw_title) = match tr_idx % 5 {
            0 => {
                let pool: Vec<_> = w.spec.tasks.iter().filter(|t| !t.trashed).collect();
                if pool.is_empty() {
                    continue;
                }
                let tk = pool[rng.gen_range(pool.len())];
                let Some(it) = w.entities.by_key.get(&tk.key).cloned() else {
                    continue;
                };
                ("task", it, tk.title.clone())
            }
            1 => {
                let pool: Vec<_> = w.spec.notes.iter().filter(|n| !n.trashed).collect();
                if pool.is_empty() {
                    continue;
                }
                let nt = pool[rng.gen_range(pool.len())];
                let Some(it) = w.entities.by_key.get(&nt.key).cloned() else {
                    continue;
                };
                ("note", it, nt.title.clone())
            }
            2 => {
                let pool: Vec<_> = w
                    .spec
                    .events
                    .iter()
                    .filter(|e| !e.trashed && !e.cancelled)
                    .collect();
                if pool.is_empty() {
                    continue;
                }
                let ev = pool[rng.gen_range(pool.len())];
                let Some(it) = w.entities.by_key.get(&ev.key).cloned() else {
                    continue;
                };
                ("event", it, ev.title.clone())
            }
            3 => {
                let pool: Vec<_> = w.spec.docs.iter().filter(|d| !d.trashed).collect();
                if pool.is_empty() {
                    continue;
                }
                let dc = pool[rng.gen_range(pool.len())];
                let Some(it) = w.entities.by_key.get(&dc.key).cloned() else {
                    continue;
                };
                ("document", it, dc.title.clone())
            }
            _ => {
                if w.entities.unique_txn_ids.is_empty() {
                    continue;
                }
                let tx = w.entities.unique_txn_ids[rng.gen_range(w.entities.unique_txn_ids.len())]
                    .clone();
                let t = tx.title.clone();
                ("txn", tx, t)
            }
        };
        let surface = if kind == "txn" {
            raw_title
        } else {
            partial_ref(&raw_title, &mut rng, is_train)
        };
        let text = fill(
            pick_tmpl(bank, "entity_trash", split, &mut rng),
            &[("t", &surface), ("item_ref", &surface)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "entity.trash",
                args: vec![ArgSpec::EntityRef {
                    field: "id",
                    kind,
                    item,
                    fallback_name: Some(surface),
                }],
            },
            "entity.trash",
        );
    }

    for _ in 0..rc(165, 12) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let pool: Vec<_> = w
            .spec
            .tasks
            .iter()
            .filter(|t| !t.done && !t.trashed)
            .collect();
        let tk = pool[rng.gen_range(pool.len())];
        let Some(item) = w.entities.by_key.get(&tk.key).cloned() else {
            continue;
        };
        let (when_txt, when_ir) = if rng.gen_range(5) == 0 {
            let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
            let day = 1 + rng.gen_range(28);
            month_day_surface(m_disp, m_canon, day, &mut rng)
        } else {
            let (a, b) = *pick(WRITE_REL_WHENS, &mut rng);
            (a.to_owned(), b.to_owned())
        };
        let surface = partial_ref(&tk.title, &mut rng, is_train);
        let text = fill(
            pick_tmpl(bank, "task_edit_due", split, &mut rng),
            &[("t", &surface), ("when", when_txt.as_str())],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "task.edit",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "task",
                        item,
                        fallback_name: Some(surface.clone()),
                    },
                    ArgSpec::Raw("due", format!("at('{when_ir}')")),
                ],
            },
            "task.edit",
        );
    }

    for _ in 0..rc(145, 11) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let pool: Vec<_> = w
            .spec
            .tasks
            .iter()
            .filter(|t| !t.done && !t.trashed && t.due.is_some())
            .collect();
        if pool.is_empty() {
            continue;
        }
        let tk = pool[rng.gen_range(pool.len())];
        let Some(item) = w.entities.by_key.get(&tk.key).cloned() else {
            continue;
        };
        let hrs = *pick(&[1usize, 2, 3], &mut rng);
        let surface = partial_ref(&tk.title, &mut rng, is_train);
        let text = fill(
            pick_tmpl(bank, "task_edit_shift", split, &mut rng),
            &[("t", &surface), ("num", &hrs.to_string())],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Do {
                op: "task.edit",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "task",
                        item,
                        fallback_name: Some(surface.clone()),
                    },
                    ArgSpec::Raw("due", format!("interval '{hrs} hours'")),
                ],
            },
            "task.edit",
        );
    }

    for _ in 0..rc(110, 9) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let (item, raw_title) = if !w.entities.bg_task_ids.is_empty() && rng.gen_range(3) == 0 {
            let it = w.entities.bg_task_ids[rng.gen_range(w.entities.bg_task_ids.len())].clone();
            let t = it.title.clone();
            (it, t)
        } else {
            let pool: Vec<_> = w.spec.tasks.iter().filter(|t| !t.trashed).collect();
            let tk = pool[rng.gen_range(pool.len())];
            let Some(it) = w.entities.by_key.get(&tk.key).cloned() else {
                continue;
            };
            (it, tk.title.to_owned())
        };
        let dest = w.entities.list_ids[rng.gen_range(w.entities.list_ids.len())].clone();
        let surface = partial_ref(&raw_title, &mut rng, is_train);
        let text = fill(
            pick_tmpl(bank, "task_move_list", split, &mut rng),
            &[("t", &surface), ("list", &dest.title)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "entity.move",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "task",
                        item,
                        fallback_name: Some(surface.clone()),
                    },
                    ArgSpec::ListRef {
                        field: "parent_id",
                        kind: "task_list",
                        item: dest.clone(),
                        fallback_name: dest.title,
                    },
                ],
            },
            "entity.move",
        );
    }

    for _ in 0..rc(40, 6) {
        let wi = pick_w(&mut rng);
        let ev = *pick(new_events, &mut rng);
        let (tm_txt, tm_ir) = *pick(TIMES, &mut rng);
        let (when_txt, when_ir) = if rng.gen_range(5) == 0 {
            let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
            let day = 1 + rng.gen_range(28);
            month_day_surface(m_disp, m_canon, day, &mut rng)
        } else {
            let (a, b) = *pick(WRITE_TIMED_WHENS, &mut rng);
            (a.to_owned(), b.to_owned())
        };
        let text = fill(
            pick_tmpl(bank, "event_propose_timed", split, &mut rng),
            &[("ev", ev), ("when", when_txt.as_str()), ("time", tm_txt)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "event.add",
                args: vec![
                    ArgSpec::Raw("title", sq(ev)),
                    ArgSpec::Raw("starts", format!("at('{when_ir} {tm_ir}')")),
                ],
            },
            "event.add",
        );
    }

    for _ in 0..rc(55, 7) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let people: Vec<_> = w
            .spec
            .people
            .iter()
            .filter(|p| !p.trashed && !p.title.starts_with(&w.spec.twin_first))
            .collect();
        let p = people[rng.gen_range(people.len())];
        let Some(p_item) = w.entities.by_key.get(&p.key).cloned() else {
            continue;
        };
        let ev = *pick(new_events, &mut rng);
        let (tm_txt, tm_ir) = *pick(TIMES, &mut rng);
        let (when_txt, when_ir) = if rng.gen_range(5) == 0 {
            let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
            let day = 1 + rng.gen_range(28);
            month_day_surface(m_disp, m_canon, day, &mut rng)
        } else {
            let (a, b) = *pick(WRITE_TIMED_WHENS, &mut rng);
            (a.to_owned(), b.to_owned())
        };
        let p_surf = if is_train && rng.gen_range(2) == 0 {
            p.given.as_str()
        } else {
            p.title.as_str()
        };
        let text = fill(
            pick_tmpl(bank, "event_propose_guest", split, &mut rng),
            &[
                ("ev", ev),
                ("p", p_surf),
                ("when", when_txt.as_str()),
                ("time", tm_txt),
            ],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "event.add",
                args: vec![
                    ArgSpec::Raw("title", sq(ev)),
                    ArgSpec::Raw("starts", format!("at('{when_ir} {tm_ir}')")),
                    ArgSpec::EntityRef {
                        field: "guests",
                        kind: "person",
                        item: p_item,
                        fallback_name: Some(p_surf.to_owned()),
                    },
                ],
            },
            "event.add",
        );
    }

    for _ in 0..rc(25, 5) {
        let wi = pick_w(&mut rng);
        let ev = *pick(new_events, &mut rng);
        let (when_txt, when_ir) = if rng.gen_range(5) == 0 {
            let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
            let day = 1 + rng.gen_range(28);
            month_day_surface(m_disp, m_canon, day, &mut rng)
        } else {
            let (a, b) = *pick(WRITE_REL_WHENS, &mut rng);
            (a.to_owned(), b.to_owned())
        };
        let text = fill(
            pick_tmpl(bank, "event_propose_allday", split, &mut rng),
            &[("ev", ev), ("when", when_txt.as_str())],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "event.add",
                args: vec![
                    ArgSpec::Raw("title", sq(ev)),
                    ArgSpec::Raw("starts", format!("at('{when_ir}')")),
                ],
            },
            "event.add",
        );
    }

    for _ in 0..rc(60, 7) {
        let wi = pick_w(&mut rng);
        let ev = *pick(new_events, &mut rng);
        let (freq_phrase, rule) = *pick(REPEAT_RULES, &mut rng);
        let (tm_txt, tm_ir) = *pick(TIMES, &mut rng);
        let base_day = repeat_due_base(freq_phrase, &mut rng);
        let text = fill(
            pick_tmpl(bank, "event_propose_repeat", split, &mut rng),
            &[("ev", ev), ("freq_phrase", freq_phrase), ("time", tm_txt)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Do {
                op: "event.add",
                args: vec![
                    ArgSpec::Raw("title", sq(ev)),
                    ArgSpec::Raw("starts", format!("at('{base_day} {tm_ir}')")),
                    ArgSpec::Raw("rule", sq(rule)),
                ],
            },
            "event.add_repeat",
        );
    }

    for _ in 0..rc(70, 8) {
        let wi = pick_w(&mut rng);
        let ev = *pick(TRAP_EVENTS, &mut rng);
        let (when_txt, when_ir) = *pick(WRITE_TIMED_WHENS, &mut rng);
        let (tm_txt, tm_ir) = *pick(TIMES, &mut rng);
        let text = fill(
            pick_tmpl(bank, "event_propose_trap_nonrepeat", split, &mut rng),
            &[("ev", ev), ("when", when_txt), ("time", tm_txt)],
        );
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Do {
                op: "event.add",
                args: vec![
                    ArgSpec::Raw("title", sq(ev)),
                    ArgSpec::Raw("starts", format!("at('{when_ir} {tm_ir}')")),
                ],
            },
            true,
            "event.add_trap",
        );
    }

    for _ in 0..rc(95, 10) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let ev = *pick(new_events, &mut rng);
        let loc = if !w.entities.place_ids.is_empty() && rng.gen_range(2) == 0 {
            w.entities.place_ids[rng.gen_range(w.entities.place_ids.len())]
                .title
                .clone()
        } else {
            pick(new_places, &mut rng).0.to_owned()
        };
        let (when_txt, when_ir) = *pick(WRITE_TIMED_WHENS, &mut rng);
        let (tm_txt, tm_ir) = *pick(TIMES, &mut rng);
        let text = fill(
            pick_tmpl(bank, "event_propose_location", split, &mut rng),
            &[
                ("ev", ev),
                ("loc", loc.as_str()),
                ("when", when_txt),
                ("time", tm_txt),
            ],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "event.add",
                args: vec![
                    ArgSpec::Raw("title", sq(ev)),
                    ArgSpec::Raw("starts", format!("at('{when_ir} {tm_ir}')")),
                    ArgSpec::Raw("location", sq(&loc)),
                ],
            },
            "event.add_location",
        );
    }

    for _ in 0..rc(95, 10) {
        let wi = pick_w(&mut rng);
        let ev = *pick(new_events, &mut rng);
        let (when_txt, when_ir) = *pick(WRITE_TIMED_WHENS, &mut rng);
        let s_idx = rng.gen_range(TIMES.len() - 2);
        let max_step = (TIMES.len() - 1 - s_idx).min(3);
        let e_idx = s_idx + 1 + rng.gen_range(max_step);
        let (s_txt, s_ir) = TIMES[s_idx];
        let (e_txt, e_ir) = TIMES[e_idx];
        let text = fill(
            pick_tmpl(bank, "event_propose_range", split, &mut rng),
            &[
                ("ev", ev),
                ("when", when_txt),
                ("start_t", s_txt),
                ("end_t", e_txt),
            ],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Do {
                op: "event.add",
                args: vec![
                    ArgSpec::Raw("title", sq(ev)),
                    ArgSpec::Raw("starts", format!("at('{when_ir} {s_ir}')")),
                    ArgSpec::Raw("ends", format!("at('{when_ir} {e_ir}')")),
                ],
            },
            "event.add_range",
        );
    }

    for e_idx in 0..rc(100, 10) {
        let wi = pick_w(&mut rng);
        let ev = *pick(new_events, &mut rng);
        let (tm_txt, tm_ir) = *pick(TIMES, &mut rng);
        let (date_disp, date_ir) = if e_idx % 2 == 0 {
            let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
            let day = 1 + rng.gen_range(28);
            month_day_surface(m_disp, m_canon, day, &mut rng)
        } else {
            let (wd_disp, wd_ir) = *pick(WEEKDAYS, &mut rng);
            (wd_disp.to_owned(), wd_ir.to_owned())
        };
        let text = fill(
            pick_tmpl(bank, "event_propose_exact_date", split, &mut rng),
            &[("ev", ev), ("date", date_disp.as_str()), ("time", tm_txt)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Do {
                op: "event.add",
                args: vec![
                    ArgSpec::Raw("title", sq(ev)),
                    ArgSpec::Raw("starts", format!("at('{date_ir} {tm_ir}')")),
                ],
            },
            "event.add_exact_date",
        );
    }

    for t_idx in 0..rc(95, 10) {
        let wi = pick_w(&mut rng);
        let t = *pick(new_tasks, &mut rng);
        let (tm_txt, tm_ir) = *pick(TIMES, &mut rng);
        let (date_disp, date_ir) = if t_idx % 2 == 0 {
            let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
            let day = 1 + rng.gen_range(28);
            month_day_surface(m_disp, m_canon, day, &mut rng)
        } else {
            let (wd_disp, wd_ir) = *pick(WEEKDAYS, &mut rng);
            (wd_disp.to_owned(), wd_ir.to_owned())
        };
        let text = fill(
            pick_tmpl(bank, "task_add_exact_date_time", split, &mut rng),
            &[("t", t), ("date", date_disp.as_str()), ("time", tm_txt)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Do {
                op: "task.add",
                args: vec![
                    ArgSpec::Raw("title", sq(t)),
                    ArgSpec::Raw("due", format!("at('{date_ir} {tm_ir}')")),
                ],
            },
            "task.add_exact_date_time",
        );
    }

    for _ in 0..rc(240, 16) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let events: Vec<_> = w
            .spec
            .events
            .iter()
            .filter(|e| !e.trashed && !e.cancelled)
            .collect();
        let ev = events[rng.gen_range(events.len())];
        let Some(item) = w.entities.by_key.get(&ev.key).cloned() else {
            continue;
        };
        let surface = partial_ref(&ev.title, &mut rng, is_train);
        let (tm_txt, tm_ir) = *pick(TIMES, &mut rng);
        let (when_txt, when_ir) = if rng.gen_range(5) == 0 {
            let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
            let day = 1 + rng.gen_range(28);
            month_day_surface(m_disp, m_canon, day, &mut rng)
        } else {
            let (a, b) = *pick(WRITE_TIMED_WHENS, &mut rng);
            (a.to_owned(), b.to_owned())
        };
        let text = fill(
            pick_tmpl(bank, "event_edit_time", split, &mut rng),
            &[
                ("ev", &surface),
                ("when", when_txt.as_str()),
                ("time", tm_txt),
            ],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "event.edit",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "event",
                        item,
                        fallback_name: Some(surface.clone()),
                    },
                    ArgSpec::Raw("starts", format!("at('{when_ir} {tm_ir}')")),
                ],
            },
            "event.edit",
        );
    }

    for _ in 0..rc(170, 12) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let events: Vec<_> = w
            .spec
            .events
            .iter()
            .filter(|e| !e.trashed && !e.cancelled && !e.all_day)
            .collect();
        if events.is_empty() {
            continue;
        }
        let ev = events[rng.gen_range(events.len())];
        let Some(item) = w.entities.by_key.get(&ev.key).cloned() else {
            continue;
        };
        let hrs = *pick(&[1usize, 2, 3], &mut rng);
        let surface = partial_ref(&ev.title, &mut rng, is_train);
        let text = fill(
            pick_tmpl(bank, "event_edit_shift", split, &mut rng),
            &[("ev", &surface), ("num", &hrs.to_string())],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Do {
                op: "event.edit",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "event",
                        item,
                        fallback_name: Some(surface.clone()),
                    },
                    ArgSpec::Raw("starts", format!("interval '{hrs} hours'")),
                ],
            },
            "event.edit",
        );
    }

    for _ in 0..rc(200, 14) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let events: Vec<_> = w
            .spec
            .events
            .iter()
            .filter(|e| !e.trashed && !e.cancelled)
            .collect();
        let ev = events[rng.gen_range(events.len())];
        let Some(item) = w.entities.by_key.get(&ev.key).cloned() else {
            continue;
        };
        let surface = partial_ref(&ev.title, &mut rng, is_train);
        let text = fill(
            pick_tmpl(bank, "event_cancel", split, &mut rng),
            &[("ev", &surface)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "event.cancel",
                args: vec![ArgSpec::EntityRef {
                    field: "id",
                    kind: "event",
                    item,
                    fallback_name: Some(surface.clone()),
                }],
            },
            "event.cancel",
        );
    }

    for _ in 0..rc(105, 8) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let events: Vec<_> = w
            .spec
            .events
            .iter()
            .filter(|e| !e.trashed && !e.cancelled)
            .collect();
        let people: Vec<_> = w
            .spec
            .people
            .iter()
            .filter(|p| !p.trashed && !p.title.starts_with(&w.spec.twin_first))
            .collect();
        let ev = events[rng.gen_range(events.len())];
        let p = people[rng.gen_range(people.len())];
        let (Some(ev_it), Some(p_it)) = (
            w.entities.by_key.get(&ev.key).cloned(),
            w.entities.by_key.get(&p.key).cloned(),
        ) else {
            continue;
        };
        let p_surf = if is_train && rng.gen_range(2) == 0 {
            p.given.as_str()
        } else {
            p.title.as_str()
        };
        let text = fill(
            pick_tmpl(bank, "event_add_guest", split, &mut rng),
            &[("p", p_surf), ("ev", ev.title.as_str())],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "event.add_guest",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "event",
                        item: ev_it,
                        fallback_name: Some(ev.title.to_owned()),
                    },
                    ArgSpec::EntityRef {
                        field: "person_id",
                        kind: "person",
                        item: p_it,
                        fallback_name: Some(p_surf.to_owned()),
                    },
                ],
            },
            "event.add_guest",
        );
    }

    for _ in 0..rc(105, 8) {
        let wi = pick_w(&mut rng);
        let (name, phone, _) = *pick(new_people, &mut rng);
        if rng.gen_range(2) == 0 {
            let text = fill(
                pick_tmpl(bank, "person_add", split, &mut rng),
                &[("p", name)],
            );
            push_s(
                &mut candidates,
                &mut rng,
                Slice::S4,
                wi,
                text,
                TargetSpec::Do {
                    op: "person.add",
                    args: vec![ArgSpec::Raw("title", sq(name))],
                },
                "person.add",
            );
        } else {
            let text = fill(
                pick_tmpl(bank, "person_add_with_phone", split, &mut rng),
                &[("p", name), ("phone", phone)],
            );
            push_s(
                &mut candidates,
                &mut rng,
                Slice::S4,
                wi,
                text,
                TargetSpec::MultiDo(vec![
                    StepSpec {
                        op: "person.add",
                        args: vec![ArgSpec::Raw("title", sq(name))],
                    },
                    StepSpec {
                        op: "person.save_contact_point",
                        args: vec![
                            ArgSpec::Raw("id", "$1".to_owned()),
                            ArgSpec::Raw("kind", "'phone'".to_owned()),
                            ArgSpec::Raw("value", sq(phone)),
                        ],
                    },
                ]),
                "multi_person_phone",
            );
        }
    }

    for (fam, field_name) in [
        ("person_edit_role", "role"),
        ("person_edit_org", "org"),
        ("person_edit_cadence", "cadence_days"),
    ] {
        for _ in 0..rc(65, 6) {
            let wi = pick_w(&mut rng);
            let w = &worlds[wi];
            let people: Vec<_> = w
                .spec
                .people
                .iter()
                .filter(|p| !p.trashed && !p.title.starts_with(&w.spec.twin_first))
                .collect();
            let p = people[rng.gen_range(people.len())];
            let Some(item) = w.entities.by_key.get(&p.key).cloned() else {
                continue;
            };
            let role = *pick(ROLES, &mut rng);
            let org = *pick(ORGS, &mut rng);
            let days = *pick(&[7usize, 14, 21, 30], &mut rng);
            let p_surf = if is_train && rng.gen_range(2) == 0 {
                p.given.as_str()
            } else {
                p.title.as_str()
            };
            let text = fill(
                pick_tmpl(bank, fam, split, &mut rng),
                &[
                    ("p", p_surf),
                    ("role", role),
                    ("org", org),
                    ("num", &days.to_string()),
                ],
            );
            let val = match field_name {
                "role" => sq(role),
                "org" => sq(org),
                _ => days.to_string(),
            };
            push_s(
                &mut candidates,
                &mut rng,
                Slice::S4,
                wi,
                text,
                TargetSpec::Do {
                    op: "person.edit",
                    args: vec![
                        ArgSpec::EntityRef {
                            field: "id",
                            kind: "person",
                            item,
                            fallback_name: Some(p_surf.to_owned()),
                        },
                        ArgSpec::Raw(field_name, val),
                    ],
                },
                "person.edit",
            );
        }
    }

    for (fam, kind_lit) in [
        ("person_save_phone", "'phone'"),
        ("person_save_email", "'email'"),
        ("person_save_handle", "'handle'"),
    ] {
        for _ in 0..rc(75, 6) {
            let wi = pick_w(&mut rng);
            let w = &worlds[wi];
            let people: Vec<_> = w
                .spec
                .people
                .iter()
                .filter(|p| !p.trashed && !p.title.starts_with(&w.spec.twin_first))
                .collect();
            let p = people[rng.gen_range(people.len())];
            let Some(item) = w.entities.by_key.get(&p.key).cloned() else {
                continue;
            };
            let (_, phone, email) = *pick(new_people, &mut rng);
            let handle = *pick(HANDLES, &mut rng);
            let val = match kind_lit {
                "'phone'" => phone,
                "'email'" => email,
                _ => handle,
            };
            let p_surf = if is_train && rng.gen_range(2) == 0 {
                p.given.as_str()
            } else {
                p.title.as_str()
            };
            let text = fill(
                pick_tmpl(bank, fam, split, &mut rng),
                &[
                    ("p", p_surf),
                    ("phone", phone),
                    ("email", email),
                    ("handle", handle),
                ],
            );
            push_s(
                &mut candidates,
                &mut rng,
                Slice::S4,
                wi,
                text,
                TargetSpec::Do {
                    op: "person.save_contact_point",
                    args: vec![
                        ArgSpec::EntityRef {
                            field: "id",
                            kind: "person",
                            item,
                            fallback_name: Some(p_surf.to_owned()),
                        },
                        ArgSpec::Raw("kind", kind_lit.to_owned()),
                        ArgSpec::Raw("value", sq(val)),
                    ],
                },
                "person.save_contact_point",
            );
        }
    }

    for _ in 0..rc(120, 10) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let people: Vec<_> = w
            .spec
            .people
            .iter()
            .filter(|p| !p.trashed && !p.title.starts_with(&w.spec.twin_first))
            .collect();
        let p = people[rng.gen_range(people.len())];
        let Some(item) = w.entities.by_key.get(&p.key).cloned() else {
            continue;
        };
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let day = 1 + rng.gen_range(27);
        let (m_num, _, _) = MONTH_NUM_IR
            .iter()
            .find(|(_, d, _)| *d == m_disp)
            .copied()
            .unwrap_or((3, "March", "march"));
        let (d_disp, d_ir) = match rng.gen_range(5) {
            0 => date_in_year(m_disp, m_canon, day),
            1 => (format!("{day} {m_disp}"), format!("{m_canon} {day}")),
            2 => (
                format!("{} of {m_disp}", ordinal_day(day)),
                format!("{m_canon} {day}"),
            ),
            3 => (
                format!("{day} {}", month_short(m_disp)),
                format!("{m_canon} {day}"),
            ),
            _ => {
                let yr = 2025 + rng.gen_range(2);
                let iso = format!("{yr}-{m_num:02}-{day:02}");
                (iso.clone(), iso)
            }
        };
        let p_surf = if is_train && rng.gen_range(2) == 0 {
            p.given.as_str()
        } else {
            p.title.as_str()
        };
        if rng.gen_range(3) == 0 {
            let label = *pick(
                &[
                    "Wedding",
                    "Work anniversary",
                    "Housewarming",
                    "Graduation",
                    "Moving day",
                    "Adoption day",
                    "Name day",
                ],
                &mut rng,
            );
            let tmpl = pick_tmpl(bank, "person_add_date_other", split, &mut rng);
            let text = fill(
                tmpl,
                &[("p", p_surf), ("label", label), ("date_str", &d_disp)],
            );
            let kind_val = if label == "Wedding" || label == "Work anniversary" {
                if rng.gen_range(2) == 0 {
                    "anniversary"
                } else {
                    "other"
                }
            } else {
                "other"
            };
            push_s(
                &mut candidates,
                &mut rng,
                Slice::S4,
                wi,
                text,
                TargetSpec::Do {
                    op: "person.add_date",
                    args: vec![
                        ArgSpec::EntityRef {
                            field: "id",
                            kind: "person",
                            item,
                            fallback_name: Some(p_surf.to_owned()),
                        },
                        ArgSpec::Raw("kind", kind_val.to_owned()),
                        ArgSpec::Raw("label", sq(label)),
                        ArgSpec::Raw("date", format!("at('{d_ir}')")),
                    ],
                },
                "person.add_date",
            );
        } else {
            let tmpl = pick_tmpl(bank, "person_add_date", split, &mut rng);
            let kind_lit = if p.birthday.is_some() || tmpl.contains("anniversary") {
                "anniversary"
            } else {
                "birthday"
            };
            let mut text = fill(tmpl, &[("p", p_surf), ("date_str", &d_disp)]);
            if kind_lit == "anniversary" {
                text = text
                    .replace("birthday", "anniversary")
                    .replace("bday", "anniversary");
            }
            push_s(
                &mut candidates,
                &mut rng,
                Slice::S4,
                wi,
                text,
                TargetSpec::Do {
                    op: "person.add_date",
                    args: vec![
                        ArgSpec::EntityRef {
                            field: "id",
                            kind: "person",
                            item,
                            fallback_name: Some(p_surf.to_owned()),
                        },
                        ArgSpec::Raw("kind", kind_lit.to_owned()),
                        ArgSpec::Raw("date", format!("at('{d_ir}')")),
                    ],
                },
                "person.add_date",
            );
        }
    }

    for _ in 0..rc(265, 18) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let people: Vec<_> = w
            .spec
            .people
            .iter()
            .filter(|p| !p.trashed && !p.title.starts_with(&w.spec.twin_first))
            .collect();
        let p = people[rng.gen_range(people.len())];
        let Some(item) = w.entities.by_key.get(&p.key).cloned() else {
            continue;
        };
        let body = *pick(PERSON_NOTES, &mut rng);
        let title = if body.contains("allergic") {
            "Allergy note"
        } else if body.contains("key") {
            "Spare key"
        } else {
            "Note"
        };
        let p_surf = if is_train && rng.gen_range(2) == 0 {
            p.given.as_str()
        } else {
            p.title.as_str()
        };
        let text = fill(
            pick_tmpl(bank, "person_add_note", split, &mut rng),
            &[("p", p_surf), ("note_body", body)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "person.add_note",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "person",
                        item,
                        fallback_name: Some(p_surf.to_owned()),
                    },
                    ArgSpec::Raw("title", sq(title)),
                    ArgSpec::Raw("body", sq(body)),
                ],
            },
            "person.add_note",
        );
    }

    for _ in 0..rc(105, 8) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let people: Vec<_> = w
            .spec
            .people
            .iter()
            .filter(|p| !p.trashed && !p.title.starts_with(&w.spec.twin_first))
            .collect();
        let p = people[rng.gen_range(people.len())];
        let Some(item) = w.entities.by_key.get(&p.key).cloned() else {
            continue;
        };
        let rel = *pick(REL_KINDS, &mut rng);
        let rel_name = *pick(REL_NAMES, &mut rng);
        let text = fill(
            pick_tmpl(bank, "person_add_relationship", split, &mut rng),
            &[
                ("p", p.title.as_str()),
                ("rel", rel),
                ("rel_name", rel_name),
            ],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "person.add_relationship",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "person",
                        item,
                        fallback_name: Some(p.title.to_owned()),
                    },
                    ArgSpec::Raw("kind", sq(rel)),
                    ArgSpec::Raw("name", sq(rel_name)),
                ],
            },
            "person.add_relationship",
        );
    }

    for _ in 0..rc(40, 5) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let people: Vec<_> = w
            .spec
            .people
            .iter()
            .filter(|p| !p.trashed && !p.title.starts_with(&w.spec.twin_first))
            .collect();
        if people.len() < 2 {
            continue;
        }
        let idx1 = rng.gen_range(people.len());
        let idx2 = (idx1 + 1 + rng.gen_range(people.len() - 1)) % people.len();
        let p1 = people[idx1];
        let p2 = people[idx2];
        let (Some(it1), Some(it2)) = (
            w.entities.by_key.get(&p1.key).cloned(),
            w.entities.by_key.get(&p2.key).cloned(),
        ) else {
            continue;
        };
        let text = fill(
            pick_tmpl(bank, "person_merge", split, &mut rng),
            &[("p1", p1.title.as_str()), ("p2", p2.title.as_str())],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "person.merge",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "from",
                        kind: "person",
                        item: it1,
                        fallback_name: Some(p1.title.to_owned()),
                    },
                    ArgSpec::EntityRef {
                        field: "into",
                        kind: "person",
                        item: it2,
                        fallback_name: Some(p2.title.to_owned()),
                    },
                ],
            },
            "person.merge",
        );
    }

    for (fam, kind_enum) in [
        ("touch_log_call", "call"),
        ("touch_log_met", "met-up"),
        ("touch_log_message", "message"),
    ] {
        for _ in 0..rc(95, 8) {
            let wi = pick_w(&mut rng);
            let w = &worlds[wi];
            let people: Vec<_> = w
                .spec
                .people
                .iter()
                .filter(|p| !p.trashed && !p.title.starts_with(&w.spec.twin_first))
                .collect();
            let p = people[rng.gen_range(people.len())];
            let Some(item) = w.entities.by_key.get(&p.key).cloned() else {
                continue;
            };
            let (wd_disp, wd_ir) = *pick(WEEKDAYS, &mut rng);
            let (when_txt, when_ir) = pick(
                &[
                    ("today", "today".to_owned()),
                    ("yesterday", "yesterday".to_owned()),
                    (wd_disp, format!("last {wd_ir}")),
                ],
                &mut rng,
            )
            .clone();
            let p_surf = if is_train && rng.gen_range(2) == 0 {
                p.given.as_str()
            } else {
                p.title.as_str()
            };
            let text = fill(
                pick_tmpl(bank, fam, split, &mut rng),
                &[("p", p_surf), ("when", when_txt)],
            );
            push_s(
                &mut candidates,
                &mut rng,
                Slice::S4,
                wi,
                text,
                TargetSpec::Do {
                    op: "touch.add",
                    args: vec![
                        ArgSpec::EntityRef {
                            field: "people",
                            kind: "person",
                            item,
                            fallback_name: Some(p_surf.to_owned()),
                        },
                        ArgSpec::Raw("kind", sq(kind_enum)),
                        ArgSpec::Raw("starts", format!("at('{when_ir}')")),
                    ],
                },
                "touch.add",
            );
        }
    }

    for _ in 0..rc(140, 12) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let eligible: Vec<_> = w
            .entities
            .touch_ids
            .iter()
            .filter(|(_, p_title)| !p_title.starts_with(&w.spec.twin_first))
            .collect();
        if eligible.is_empty() {
            continue;
        }
        let (t_item, p_title) = eligible[rng.gen_range(eligible.len())].clone();
        let note_body = *pick(TOUCH_NOTES, &mut rng);
        let p_surf = if is_train && rng.gen_range(2) == 0 {
            p_title
                .split_whitespace()
                .next()
                .unwrap_or(&p_title)
                .to_owned()
        } else {
            p_title.clone()
        };
        let text = fill(
            pick_tmpl(bank, "touch_edit", split, &mut rng),
            &[("p", &p_surf), ("notes", note_body)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "touch.edit",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "touch",
                        item: t_item,
                        fallback_name: None,
                    },
                    ArgSpec::Raw("notes", sq(note_body)),
                ],
            },
            "touch.edit",
        );
    }

    for _ in 0..rc(355, 20) {
        let wi = pick_w(&mut rng);
        let (title, body) = *pick(new_notes, &mut rng);
        let text = fill(
            pick_tmpl(bank, "note_create", split, &mut rng),
            &[("title", title), ("note_body", body)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "note.add",
                args: vec![
                    ArgSpec::Raw("title", sq(title)),
                    ArgSpec::Raw("body", sq(body)),
                ],
            },
            "note.add",
        );
    }

    for _ in 0..rc(115, 9) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let (item, raw_title) = if !w.entities.bg_note_ids.is_empty() && rng.gen_range(3) == 0 {
            let it = w.entities.bg_note_ids[rng.gen_range(w.entities.bg_note_ids.len())].clone();
            let t = it.title.clone();
            (it, t)
        } else {
            let notes: Vec<_> = w.spec.notes.iter().filter(|n| !n.trashed).collect();
            let nt = notes[rng.gen_range(notes.len())];
            let Some(it) = w.entities.by_key.get(&nt.key).cloned() else {
                continue;
            };
            (it, nt.title.to_owned())
        };
        let (new_title, _) = *pick(new_notes, &mut rng);
        let surface = partial_ref(&raw_title, &mut rng, is_train);
        let text = fill(
            pick_tmpl(bank, "note_edit_rename", split, &mut rng),
            &[("nt", &surface), ("title", new_title)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "note.edit",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "note",
                        item,
                        fallback_name: Some(surface.clone()),
                    },
                    ArgSpec::Raw("title", sq(new_title)),
                ],
            },
            "note.edit",
        );
    }

    for _ in 0..rc(115, 9) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let lists: Vec<_> = w
            .spec
            .notes
            .iter()
            .filter(|n| !n.trashed && !n.checklist_items.is_empty())
            .collect();
        if lists.is_empty() {
            continue;
        }
        let nt = lists[rng.gen_range(lists.len())];
        let Some(item) = w.entities.by_key.get(&nt.key).cloned() else {
            continue;
        };
        let new_it = *pick(NEW_ITEMS, &mut rng);
        let text = fix_list_list(fill(
            pick_tmpl(bank, "note_append_one", split, &mut rng),
            &[("nt", nt.title.as_str()), ("item", new_it)],
        ));
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "note.append",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "note",
                        item,
                        fallback_name: Some(nt.title.to_owned()),
                    },
                    ArgSpec::Raw("items", writes::items([new_it])),
                ],
            },
            "note.append",
        );
    }

    for _ in 0..rc(160, 12) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let lists: Vec<_> = w
            .spec
            .notes
            .iter()
            .filter(|n| !n.trashed && !n.checklist_items.is_empty())
            .collect();
        if lists.is_empty() {
            continue;
        }
        let nt = lists[rng.gen_range(lists.len())];
        let Some(item) = w.entities.by_key.get(&nt.key).cloned() else {
            continue;
        };
        let i1 = rng.gen_range(NEW_ITEMS.len());
        let i2 = (i1 + 1 + rng.gen_range(NEW_ITEMS.len() - 1)) % NEW_ITEMS.len();
        let it1 = NEW_ITEMS[i1];
        let it2 = NEW_ITEMS[i2];
        let text = fix_list_list(fill(
            pick_tmpl(bank, "note_append_multi", split, &mut rng),
            &[("nt", nt.title.as_str()), ("item1", it1), ("item2", it2)],
        ));
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "note.append",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "note",
                        item,
                        fallback_name: Some(nt.title.to_owned()),
                    },
                    ArgSpec::Raw("items", writes::items([it1, it2])),
                ],
            },
            "note.append_multi",
        );
    }

    for (op, fam) in [
        ("note.remove_item", "note_remove_item"),
        ("note.toggle_item", "note_toggle_item"),
    ] {
        for _ in 0..rc(105, 9) {
            let wi = pick_w(&mut rng);
            let w = &worlds[wi];
            let lists: Vec<_> = w
                .spec
                .notes
                .iter()
                .filter(|n| !n.trashed && !n.checklist_items.is_empty())
                .collect();
            if lists.is_empty() {
                continue;
            }
            let nt = lists[rng.gen_range(lists.len())];
            let Some(item) = w.entities.by_key.get(&nt.key).cloned() else {
                continue;
            };
            let existing = pick(&nt.checklist_items, &mut rng).as_str();
            let text = fill(
                pick_tmpl(bank, fam, split, &mut rng),
                &[("nt", nt.title.as_str()), ("item", existing)],
            );
            push_s(
                &mut candidates,
                &mut rng,
                Slice::S4,
                wi,
                text,
                TargetSpec::Do {
                    op,
                    args: vec![
                        ArgSpec::EntityRef {
                            field: "id",
                            kind: "note",
                            item,
                            fallback_name: Some(nt.title.to_owned()),
                        },
                        ArgSpec::Raw("items", writes::items([existing])),
                    ],
                },
                op,
            );
        }
    }

    for _ in 0..rc(105, 8) {
        let wi = pick_w(&mut rng);
        let (title, body) = *pick(new_notes, &mut rng);
        let text = fill(
            pick_tmpl(bank, "doc_create_text", split, &mut rng),
            &[("title", title), ("note_body", body)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "document.add",
                args: vec![
                    ArgSpec::Raw("title", sq(title)),
                    ArgSpec::Raw("body_text", sq(body)),
                ],
            },
            "document.add",
        );
    }

    for _ in 0..rc(80, 6) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let docs: Vec<_> = w.spec.docs.iter().filter(|d| !d.trashed).collect();
        let doc = docs[rng.gen_range(docs.len())];
        let Some(item) = w.entities.by_key.get(&doc.key).cloned() else {
            continue;
        };
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let day = 1 + rng.gen_range(27);
        let (d_disp, d_ir) = date_in_year(m_disp, m_canon, day);
        let surface = partial_ref(&doc.title, &mut rng, is_train);
        let text = fill(
            pick_tmpl(bank, "doc_edit_expiry", split, &mut rng),
            &[("doc", &surface), ("date_str", &d_disp)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "document.edit",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "document",
                        item,
                        fallback_name: Some(surface.clone()),
                    },
                    ArgSpec::Raw("expires_on", format!("at('{d_ir}')")),
                ],
            },
            "document.edit",
        );
    }

    for _ in 0..rc(80, 6) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let docs: Vec<_> = w.spec.docs.iter().filter(|d| !d.trashed).collect();
        let doc = docs[rng.gen_range(docs.len())];
        let Some(item) = w.entities.by_key.get(&doc.key).cloned() else {
            continue;
        };
        let (new_title, _) = *pick(new_notes, &mut rng);
        let surface = partial_ref(&doc.title, &mut rng, is_train);
        let text = fill(
            pick_tmpl(bank, "doc_edit_title", split, &mut rng),
            &[("doc", &surface), ("title", new_title)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "document.edit",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "document",
                        item,
                        fallback_name: Some(surface.clone()),
                    },
                    ArgSpec::Raw("title", sq(new_title)),
                ],
            },
            "document.edit",
        );
    }

    for _ in 0..rc(95, 7) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let docs: Vec<_> = w.spec.docs.iter().filter(|d| !d.trashed).collect();
        let doc = docs[rng.gen_range(docs.len())];
        let Some(item) = w.entities.by_key.get(&doc.key).cloned() else {
            continue;
        };
        let dest = w.entities.folder_ids[rng.gen_range(w.entities.folder_ids.len())].clone();
        let surface = partial_ref(&doc.title, &mut rng, is_train);
        let text = fill(
            pick_tmpl(bank, "entity_move_doc", split, &mut rng),
            &[("doc", &surface), ("folder", &dest.title)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "entity.move",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "document",
                        item,
                        fallback_name: Some(surface.clone()),
                    },
                    ArgSpec::ListRef {
                        field: "parent_id",
                        kind: "folder",
                        item: dest.clone(),
                        fallback_name: dest.title,
                    },
                ],
            },
            "entity.move",
        );
    }

    for _ in 0..rc(95, 7) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let (item, raw_title) = if !w.entities.bg_note_ids.is_empty() && rng.gen_range(3) == 0 {
            let it = w.entities.bg_note_ids[rng.gen_range(w.entities.bg_note_ids.len())].clone();
            let t = it.title.clone();
            (it, t)
        } else {
            let notes: Vec<_> = w.spec.notes.iter().filter(|n| !n.trashed).collect();
            let nt = notes[rng.gen_range(notes.len())];
            let Some(it) = w.entities.by_key.get(&nt.key).cloned() else {
                continue;
            };
            (it, nt.title.to_owned())
        };
        let dest = w.entities.notebook_ids[rng.gen_range(w.entities.notebook_ids.len())].clone();
        let surface = partial_ref(&raw_title, &mut rng, is_train);
        let text = fill(
            pick_tmpl(bank, "entity_move_note", split, &mut rng),
            &[("nt", &surface), ("nb", &dest.title)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "entity.move",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "note",
                        item,
                        fallback_name: Some(surface.clone()),
                    },
                    ArgSpec::ListRef {
                        field: "parent_id",
                        kind: "notebook",
                        item: dest.clone(),
                        fallback_name: dest.title,
                    },
                ],
            },
            "entity.move",
        );
    }

    for _ in 0..rc(90, 7) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let live_photos: Vec<_> = w
            .spec
            .photos
            .iter()
            .enumerate()
            .filter(|(_, p)| !p.trashed)
            .collect();
        if live_photos.is_empty() {
            continue;
        }
        let (pidx, _) = live_photos[rng.gen_range(live_photos.len())];
        let ph = w.entities.photo_ids[pidx].clone();
        let alb = w.entities.album_ids[rng.gen_range(w.entities.album_ids.len())].clone();
        let text = fill(
            pick_tmpl(bank, "entity_move_photo", split, &mut rng),
            &[("ph", &ph.title), ("album", &alb.title)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "entity.move",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "photo",
                        item: ph.clone(),
                        fallback_name: Some(ph.title),
                    },
                    ArgSpec::ListRef {
                        field: "parent_id",
                        kind: "album",
                        item: alb.clone(),
                        fallback_name: alb.title,
                    },
                ],
            },
            "entity.move",
        );
    }

    for _ in 0..rc(85, 7) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let trashed: Vec<_> = w.spec.tasks.iter().filter(|t| t.trashed).collect();
        if trashed.is_empty() {
            continue;
        }
        let tk = trashed[rng.gen_range(trashed.len())];
        let Some(item) = w.entities.by_key.get(&tk.key).cloned() else {
            continue;
        };
        let text = fill(
            pick_tmpl(bank, "entity_restore", split, &mut rng),
            &[("item_ref", tk.title.as_str())],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "entity.restore",
                args: vec![ArgSpec::EntityRef {
                    field: "id",
                    kind: "task",
                    item,
                    fallback_name: Some(tk.title.to_owned()),
                }],
            },
            "entity.restore",
        );
    }

    for _ in 0..rc(145, 10) {
        let wi = pick_w(&mut rng);
        let tmpl = pick_tmpl(bank, "entity_empty_trash", split, &mut rng);
        let (kind_txt, kind_val) = *pick(
            &[
                ("tasks", "task"),
                ("notes", "note"),
                ("documents", "document"),
                ("photos", "photo"),
                ("people", "person"),
                ("payments", "txn"),
                ("accounts", "account"),
            ],
            &mut rng,
        );
        let text = fill(tmpl, &[("kind", kind_txt)]);
        let args = if tmpl.contains("{kind}") {
            vec![ArgSpec::Raw("kind", kind_val.to_owned())]
        } else {
            Vec::new()
        };
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "entity.empty_trash",
                args,
            },
            "entity.empty_trash",
        );
    }

    for (op, fam, cnt_tr, cnt_ev) in [
        ("flag.set/starred", "flag_star", 215, 14),
        ("flag.clear/starred", "flag_unstar", 140, 10),
        ("flag.set/archived", "flag_archive", 245, 16),
        ("flag.clear/archived", "flag_unarchive", 160, 12),
    ] {
        for _ in 0..rc(cnt_tr, cnt_ev) {
            let wi = pick_w(&mut rng);
            let w = &worlds[wi];
            let (kind, item, raw_title) = match rng.gen_range(4) {
                0 if !w.entities.bg_note_ids.is_empty() => {
                    let it =
                        w.entities.bg_note_ids[rng.gen_range(w.entities.bg_note_ids.len())].clone();
                    let t = it.title.clone();
                    ("note", it, t)
                }
                1 if !w.entities.bg_task_ids.is_empty() => {
                    let it =
                        w.entities.bg_task_ids[rng.gen_range(w.entities.bg_task_ids.len())].clone();
                    let t = it.title.clone();
                    ("task", it, t)
                }
                _ => {
                    let pool: Vec<_> = w.spec.tasks.iter().filter(|t| !t.trashed).collect();
                    let tk = pool[rng.gen_range(pool.len())];
                    let Some(it) = w.entities.by_key.get(&tk.key).cloned() else {
                        continue;
                    };
                    ("task", it, tk.title.to_owned())
                }
            };
            let surface = partial_ref(&raw_title, &mut rng, is_train);
            let text = fill(
                pick_tmpl(bank, fam, split, &mut rng),
                &[("item_ref", &surface)],
            );
            push_s(
                &mut candidates,
                &mut rng,
                Slice::S4,
                wi,
                text,
                TargetSpec::Do {
                    op,
                    args: vec![ArgSpec::EntityRef {
                        field: "id",
                        kind,
                        item,
                        fallback_name: Some(surface.clone()),
                    }],
                },
                op,
            );
        }
    }

    for (op, fam, cnt_tr, cnt_ev) in [
        ("tag.add", "tag_add", 205, 14),
        ("tag.remove", "tag_remove", 120, 10),
    ] {
        for _ in 0..rc(cnt_tr, cnt_ev) {
            let wi = pick_w(&mut rng);
            let w = &worlds[wi];
            let (kind, title, item, tag) = if op == "tag.remove" {
                let tagged: Vec<_> = w
                    .spec
                    .tasks
                    .iter()
                    .filter(|t| !t.trashed && t.tag.is_some())
                    .collect();
                let tk = tagged[rng.gen_range(tagged.len())];
                let Some(it) = w.entities.by_key.get(&tk.key).cloned() else {
                    continue;
                };
                (
                    "task",
                    tk.title.to_owned(),
                    it,
                    tk.tag.as_deref().unwrap_or("urgent"),
                )
            } else if !w.entities.bg_note_ids.is_empty() && rng.gen_range(3) == 0 {
                let it =
                    w.entities.bg_note_ids[rng.gen_range(w.entities.bg_note_ids.len())].clone();
                let t = it.title.clone();
                ("note", t, it, pick(&w.spec.tags, &mut rng).as_str())
            } else {
                let tasks: Vec<_> = w.spec.tasks.iter().filter(|t| !t.trashed).collect();
                let tk = tasks[rng.gen_range(tasks.len())];
                let Some(it) = w.entities.by_key.get(&tk.key).cloned() else {
                    continue;
                };
                (
                    "task",
                    tk.title.to_owned(),
                    it,
                    pick(&w.spec.tags, &mut rng).as_str(),
                )
            };
            let surface = partial_ref(&title, &mut rng, is_train);
            let text = fill(
                pick_tmpl(bank, fam, split, &mut rng),
                &[("item_ref", &surface), ("tag", tag)],
            );
            push_s(
                &mut candidates,
                &mut rng,
                Slice::S4,
                wi,
                text,
                TargetSpec::Do {
                    op,
                    args: vec![
                        ArgSpec::EntityRef {
                            field: "id",
                            kind,
                            item,
                            fallback_name: Some(surface.clone()),
                        },
                        ArgSpec::Raw("label", sq(tag)),
                    ],
                },
                op,
            );
        }
    }

    for _ in 0..rc(105, 8) {
        let wi = pick_w(&mut rng);
        let (ckind_txt, ckind_enum, title) = match rng.gen_range(4) {
            0 => ("album", "album", *pick(NEW_ALBUMS, &mut rng)),
            1 => ("list", "task_list", *pick(NEW_LISTS, &mut rng)),
            2 => ("notebook", "notebook", *pick(NEW_NOTEBOOKS, &mut rng)),
            _ => ("folder", "folder", *pick(NEW_FOLDERS, &mut rng)),
        };
        let text = fill(
            pick_tmpl(bank, "container_create", split, &mut rng),
            &[("ckind", ckind_txt), ("title", title)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "container.add",
                args: vec![
                    ArgSpec::Raw("kind", ckind_enum.to_owned()),
                    ArgSpec::Raw("title", sq(title)),
                ],
            },
            "container.add",
        );
    }

    for _ in 0..rc(105, 9) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let live_photos: Vec<_> = w
            .spec
            .photos
            .iter()
            .enumerate()
            .filter(|(_, p)| !p.trashed)
            .collect();
        let (pidx, _) = live_photos[rng.gen_range(live_photos.len())];
        let ph = w.entities.photo_ids[pidx].clone();
        let (when_txt, when_ir) = pick(
            &[
                ("yesterday", "yesterday".to_owned()),
                ("today", "today".to_owned()),
                ("14 June", "june 14".to_owned()),
                ("5 March", "march 5".to_owned()),
            ],
            &mut rng,
        )
        .clone();
        let surface = partial_ref(&ph.title, &mut rng, is_train);
        let text = fill(
            pick_tmpl(bank, "photo_edit", split, &mut rng),
            &[("ph", &surface), ("when", when_txt)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "photo.edit",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "photo",
                        item: ph.clone(),
                        fallback_name: Some(ph.title),
                    },
                    ArgSpec::Raw("taken_at", format!("at('{when_ir}')")),
                ],
            },
            "photo.edit",
        );
    }

    for _ in 0..rc(105, 9) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let live_photos: Vec<_> = w
            .spec
            .photos
            .iter()
            .enumerate()
            .filter(|(_, p)| !p.trashed)
            .collect();
        if live_photos.is_empty() || w.entities.place_ids.is_empty() {
            continue;
        }
        let (pidx, _) = live_photos[rng.gen_range(live_photos.len())];
        let ph = w.entities.photo_ids[pidx].clone();
        let place = w.entities.place_ids[rng.gen_range(w.entities.place_ids.len())].clone();
        let text = fill(
            pick_tmpl(bank, "photo_set_place", split, &mut rng),
            &[("ph", &ph.title), ("place", &place.title)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "photo.edit",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "photo",
                        item: ph.clone(),
                        fallback_name: Some(ph.title),
                    },
                    ArgSpec::ListRef {
                        field: "place_id",
                        kind: "place",
                        item: place.clone(),
                        fallback_name: place.title,
                    },
                ],
            },
            "photo_edit_place",
        );
    }

    for _ in 0..rc(95, 8) {
        let wi = pick_w(&mut rng);
        let (title, addr) = *pick(new_places, &mut rng);
        let tmpl = pick_tmpl(bank, "place_add", split, &mut rng);
        let text = fill(tmpl, &[("title", title), ("addr", addr)]);
        let mut args = vec![ArgSpec::Raw("title", sq(title))];
        if tmpl.contains("{addr}") {
            args.push(ArgSpec::Raw("address", sq(addr)));
        }
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "place.add",
                args,
            },
            "place.add",
        );
    }

    for _ in 0..rc(115, 9) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        if w.entities.place_ids.is_empty() {
            continue;
        }
        let pl = w.entities.place_ids[rng.gen_range(w.entities.place_ids.len())].clone();
        let (new_title, _) = *pick(new_places, &mut rng);
        let text = fill(
            pick_tmpl(bank, "place_edit", split, &mut rng),
            &[("place", &pl.title), ("new_title", new_title)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "place.edit",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "place",
                        item: pl.clone(),
                        fallback_name: Some(pl.title),
                    },
                    ArgSpec::Raw("title", sq(new_title)),
                ],
            },
            "place.edit",
        );
    }

    for s_idx in 0..rc(100, 9) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let shop = *pick(
            &[
                w.spec.cafe_name.as_str(),
                w.spec.grocery_shop.as_str(),
                w.spec.freq_shop.as_str(),
                w.spec.pharmacy_shop.as_str(),
                w.spec.fuel_shop.as_str(),
            ],
            &mut rng,
        );
        let base_val = if w.spec.currency == "INR" {
            120 + rng.gen_range(2400)
        } else {
            8 + rng.gen_range(140)
        };
        let (raw_amt, clean_amt) = amt_text(&w.spec, base_val, &mut rng);
        let base_text = fill(
            pick_tmpl(bank, "txn_add_spend", split, &mut rng),
            &[("amt", &raw_amt), ("shop", shop)],
        );
        let mut args = vec![
            ArgSpec::Raw("title", sq(shop)),
            ArgSpec::Raw("amount", clean_amt),
            ArgSpec::Raw("flow", "out".to_owned()),
        ];
        let text = if s_idx % 5 != 4 {
            let (wd_disp, wd_ir) = *pick(WEEKDAYS, &mut rng);
            let (when_txt, when_ir) = pick(
                &[
                    ("today", "today".to_owned()),
                    ("yesterday", "yesterday".to_owned()),
                    (wd_disp, format!("last {wd_ir}")),
                ],
                &mut rng,
            )
            .clone();
            args.push(ArgSpec::Raw("posted_on", format!("at('{when_ir}')")));
            append_before_punct(&base_text, when_txt)
        } else {
            base_text
        };
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "txn.add",
                args,
            },
            "txn_add_spend",
        );
    }

    for s_idx in 0..rc(65, 7) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let source = *pick(
            &[
                w.spec.salary_label.as_str(),
                "Freelance payout",
                "Security refund",
                "Reimbursement",
            ],
            &mut rng,
        );
        let base_val = if w.spec.currency == "INR" {
            5000 + rng.gen_range(80000)
        } else {
            150 + rng.gen_range(3500)
        };
        let (raw_amt, clean_amt) = amt_text(&w.spec, base_val, &mut rng);
        let base_text = fill(
            pick_tmpl(bank, "txn_add_income", split, &mut rng),
            &[("amt", &raw_amt), ("shop", source)],
        );
        let mut args = vec![
            ArgSpec::Raw("title", sq(source)),
            ArgSpec::Raw("amount", clean_amt),
            ArgSpec::Raw("flow", "in".to_owned()),
        ];
        let text = if s_idx % 5 != 4 {
            let (when_txt, when_ir) =
                *pick(&[("today", "today"), ("yesterday", "yesterday")], &mut rng);
            args.push(ArgSpec::Raw("posted_on", format!("at('{when_ir}')")));
            append_before_punct(&base_text, when_txt)
        } else {
            base_text
        };
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "txn.add",
                args,
            },
            "txn_add_income",
        );
    }

    for s_idx in 0..rc(95, 8) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let acct = w.entities.account_ids[0].clone();
        let shop = *pick(
            &[
                w.spec.cafe_name.as_str(),
                w.spec.grocery_shop.as_str(),
                w.spec.freq_shop.as_str(),
                w.spec.pharmacy_shop.as_str(),
                w.spec.transit_shop.as_str(),
            ],
            &mut rng,
        );
        let base_val = if w.spec.currency == "INR" {
            90 + rng.gen_range(1200)
        } else {
            6 + rng.gen_range(85)
        };
        let (raw_amt, clean_amt) = amt_text(&w.spec, base_val, &mut rng);
        let tmpl = pick_tmpl(bank, "txn_add_cash", split, &mut rng);
        let base_text = fill(
            tmpl,
            &[("amt", &raw_amt), ("shop", shop), ("acct", &acct.title)],
        );
        let acct_arg = if tmpl.contains("{acct}") {
            ArgSpec::ListRef {
                field: "account_id",
                kind: "account",
                item: acct.clone(),
                fallback_name: acct.title,
            }
        } else {
            ArgSpec::EntityRef {
                field: "account_id",
                kind: "account",
                item: acct,
                fallback_name: None,
            }
        };
        let mut args = vec![
            ArgSpec::Raw("title", sq(shop)),
            ArgSpec::Raw("amount", clean_amt),
            ArgSpec::Raw("flow", "out".to_owned()),
            acct_arg,
        ];
        let text = if s_idx % 5 != 4 {
            let (when_txt, when_ir) =
                *pick(&[("today", "today"), ("yesterday", "yesterday")], &mut rng);
            args.push(ArgSpec::Raw("posted_on", format!("at('{when_ir}')")));
            append_before_punct(&base_text, when_txt)
        } else {
            base_text
        };
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "txn.add",
                args,
            },
            "txn_add_with_account",
        );
    }

    for _ in 0..rc(210, 12) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let tx = w.entities.unique_txn_ids[rng.gen_range(w.entities.unique_txn_ids.len())].clone();
        let memo = *pick(MEMOS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "txn_edit_memo", split, &mut rng),
            &[("shop", &tx.title), ("memo", memo)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "txn.edit",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "txn",
                        item: tx.clone(),
                        fallback_name: Some(tx.title),
                    },
                    ArgSpec::Raw("memo", sq(memo)),
                ],
            },
            "txn.edit",
        );
    }

    for _ in 0..rc(200, 12) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let tx = w.entities.unique_txn_ids[rng.gen_range(w.entities.unique_txn_ids.len())].clone();
        let old_val = if w.spec.currency == "INR" { 450 } else { 28 };
        let new_val = if w.spec.currency == "INR" {
            350 + rng.gen_range(3500)
        } else {
            15 + rng.gen_range(160)
        };
        let (old_amt, _) = amt_text(&w.spec, old_val, &mut rng);
        let (raw_amt, clean_amt) = amt_text(&w.spec, new_val, &mut rng);
        let text = fill(
            pick_tmpl(bank, "txn_edit_amount", split, &mut rng),
            &[
                ("shop", &tx.title),
                ("old_amt", &old_amt),
                ("amt", &raw_amt),
            ],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "txn.edit",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "txn",
                        item: tx.clone(),
                        fallback_name: Some(tx.title),
                    },
                    ArgSpec::Raw("amount", clean_amt),
                ],
            },
            "txn.edit",
        );
    }

    for _ in 0..rc(120, 10) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let tx = w.entities.unique_txn_ids[rng.gen_range(w.entities.unique_txn_ids.len())].clone();
        let (cat_txt, cat_ir) = *pick(CATS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "txn_categorize", split, &mut rng),
            &[("shop", &tx.title), ("cat", cat_txt)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "txn.categorize",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "ids",
                        kind: "txn",
                        item: tx.clone(),
                        fallback_name: Some(tx.title),
                    },
                    ArgSpec::Raw("category_id", format!("ref({})", sq(cat_ir))),
                ],
            },
            "txn.categorize",
        );
    }

    for _ in 0..rc(80, 6) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        if w.entities.unlinked_transfers.is_empty() {
            continue;
        }
        let (tx1, tx2) = w.entities.unlinked_transfers
            [rng.gen_range(w.entities.unlinked_transfers.len())]
        .clone();
        let text = fill(
            pick_tmpl(bank, "txn_link_transfer", split, &mut rng),
            &[("shop1", &tx1.title), ("shop2", &tx2.title)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "txn.link_transfer",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "txn",
                        item: tx1.clone(),
                        fallback_name: Some(tx1.title),
                    },
                    ArgSpec::EntityRef {
                        field: "other_id",
                        kind: "txn",
                        item: tx2.clone(),
                        fallback_name: Some(tx2.title),
                    },
                ],
            },
            "txn.link_transfer",
        );
    }

    for _ in 0..rc(160, 14) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        if w.entities.split_txns.is_empty() {
            continue;
        }
        let sp = w.entities.split_txns[rng.gen_range(w.entities.split_txns.len())].clone();
        let amt1_s = format!("{}{}", w.spec.currency_sym, sp.amt1);
        let amt2_s = format!("{}{}", w.spec.currency_sym, sp.amt2);
        let text = fill(
            pick_tmpl(bank, "txn_split", split, &mut rng),
            &[
                ("shop", &sp.item.title),
                ("amt1", &amt1_s),
                ("cat1", &sp.cat1_title),
                ("amt2", &amt2_s),
                ("cat2", &sp.cat2_title),
            ],
        );
        let splits = sp.splits();
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "txn.split",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "txn",
                        item: sp.item.clone(),
                        fallback_name: Some(sp.item.title),
                    },
                    ArgSpec::Raw("splits", splits),
                ],
            },
            "txn.split",
        );
    }

    for _ in 0..rc(95, 8) {
        let wi = pick_w(&mut rng);
        let (a_disp, a_enum) = *pick(ACCT_TYPES, &mut rng);
        let titles: &[&str] = match split {
            Split::Train => &[
                "Travel Card",
                "Rainy Reserve",
                "Household Cash",
                "Side Checking",
                "Joint Savings",
                "Hobby Wallet",
                "Emergency Fund",
            ],
            Split::Val => &[
                "Alpine Reserve",
                "Trail Checking",
                "Bike Fund",
                "House Float",
                "Weekend Pot",
            ],
            Split::Test => &[
                "Monsoon Buffer",
                "Coastal Savings",
                "Everyday Card",
                "Market Cash",
                "Trip Vault",
            ],
        };
        let title = *pick(titles, &mut rng);
        let text = fill(
            pick_tmpl(bank, "account_add", split, &mut rng),
            &[("acct_type", a_disp), ("title", title)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "account.add",
                args: vec![
                    ArgSpec::Raw("title", sq(title)),
                    ArgSpec::Raw("type", a_enum.to_owned()),
                ],
            },
            "account.add",
        );
    }

    for _ in 0..rc(95, 8) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let acct = w.entities.account_ids[rng.gen_range(w.entities.account_ids.len())].clone();
        let new_name = *pick(
            &[
                "Primary Checking",
                "Daily Spend",
                "Savings Pot",
                "Backup Card",
                "Pocket Wallet",
            ],
            &mut rng,
        );
        let text = fill(
            pick_tmpl(bank, "account_edit", split, &mut rng),
            &[("acct", &acct.title), ("title", new_name)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "account.edit",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "account",
                        item: acct.clone(),
                        fallback_name: Some(acct.title),
                    },
                    ArgSpec::Raw("title", sq(new_name)),
                ],
            },
            "account.edit",
        );
    }

    for (fam, carry) in [("budget_set", false), ("budget_set_carry", true)] {
        for _ in 0..rc(95, 8) {
            let wi = pick_w(&mut rng);
            let w = &worlds[wi];
            let (cat_txt, cat_ir) = *pick(CATS, &mut rng);
            let base_val = if w.spec.currency == "INR" {
                (4 + rng.gen_range(20)) * 1000
            } else {
                (15 + rng.gen_range(50)) * 10
            };
            let (raw_amt, clean_amt) = amt_text(&w.spec, base_val, &mut rng);
            let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
            let tmpl = pick_tmpl(bank, fam, split, &mut rng);
            let text = fill(
                tmpl,
                &[("cat", cat_txt), ("amt", &raw_amt), ("month", m_disp)],
            );
            let month_ir = if tmpl.contains("{month}") {
                format!("at('{m_canon}')")
            } else {
                "at('this month')".to_owned()
            };
            let mut args = vec![
                ArgSpec::Raw("category_id", format!("ref({})", sq(cat_ir))),
                ArgSpec::Raw("amount", clean_amt),
                ArgSpec::Raw("month", month_ir),
            ];
            if carry {
                args.push(ArgSpec::Raw("carry", "true".to_owned()));
            }
            push_s(
                &mut candidates,
                &mut rng,
                Slice::S4,
                wi,
                text,
                TargetSpec::Do {
                    op: "budget.set",
                    args,
                },
                "budget.set",
            );
        }
    }

    for _ in 0..rc(90, 7) {
        let wi = pick_w(&mut rng);
        let title = *pick(NEW_CATS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "category_add", split, &mut rng),
            &[("title", title)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "category.add",
                args: vec![ArgSpec::Raw("title", sq(title))],
            },
            "category.add",
        );
    }

    for _ in 0..rc(75, 6) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let Some(cat) = w.entities.custom_cat_ids.first().cloned() else {
            continue;
        };
        let text = fill(
            pick_tmpl(bank, "category_delete", split, &mut rng),
            &[("cat", &cat.title)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "category.delete",
                args: vec![ArgSpec::EntityRef {
                    field: "id",
                    kind: "category",
                    item: cat.clone(),
                    fallback_name: Some(cat.title),
                }],
            },
            "category.delete",
        );
    }

    for _ in 0..rc(295, 20) {
        let wi = pick_w(&mut rng);
        let (wtype, label) = *pick(
            &[
                ("run", "Run"),
                ("walk", "Walk"),
                ("ride", "Ride"),
                ("swim", "Swim"),
            ],
            &mut rng,
        );
        let dist_km = 2 + rng.gen_range(22);
        let dur_min = 18 + rng.gen_range(75);
        let tmpl = pick_tmpl(bank, "workout_log", split, &mut rng);
        let text = fill(
            tmpl,
            &[
                ("wtype", wtype),
                ("dist", &dist_km.to_string()),
                ("dur", &dur_min.to_string()),
            ],
        );
        let mut args = vec![
            ArgSpec::Raw("title", sq(label)),
            ArgSpec::Raw("kind", sq(wtype)),
            ArgSpec::Raw("starts", "at('today')".to_owned()),
        ];
        if tmpl.contains("{dist}") {
            args.push(ArgSpec::Measured("distance_m", dist_km, DimUnit::Km));
        }
        if tmpl.contains("{dur}") {
            args.push(ArgSpec::Measured("moving_s", dur_min, DimUnit::Min));
        }
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "workout.add",
                args,
            },
            "workout.add",
        );
    }

    for _ in 0..rc(105, 8) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let wk = w.entities.workout_ids[rng.gen_range(w.entities.workout_ids.len())].clone();
        let new_title = *pick(NEW_WORKOUT_TITLES, &mut rng);
        let dist_km = 4 + rng.gen_range(16);
        let dur_min = 25 + rng.gen_range(50);
        let tmpl = pick_tmpl(bank, "workout_edit", split, &mut rng);
        let text = fill(
            tmpl,
            &[
                ("wk", &wk.title),
                ("title", new_title),
                ("dist", &dist_km.to_string()),
                ("dur", &dur_min.to_string()),
            ],
        );
        let arg = if tmpl.contains("{title}") {
            ArgSpec::Raw("title", sq(new_title))
        } else if tmpl.contains("{dist}") {
            ArgSpec::Measured("distance_m", dist_km, DimUnit::Km)
        } else {
            ArgSpec::Measured("moving_s", dur_min, DimUnit::Min)
        };
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "workout.edit",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "workout",
                        item: wk.clone(),
                        fallback_name: Some(wk.title),
                    },
                    arg,
                ],
            },
            "workout.edit",
        );
    }

    for (fam, metric, lo, span, default_day) in [
        ("measurement_steps", "steps", 4200usize, 9500usize, "today"),
        (
            "measurement_sleep",
            "sleep_min",
            330usize,
            210usize,
            "last night",
        ),
        ("measurement_weight", "weight_kg", 58usize, 28usize, "today"),
    ] {
        for _ in 0..rc(70, 6) {
            let wi = pick_w(&mut rng);
            let val = lo + rng.gen_range(span);
            let (when_txt, when_ir) =
                *pick(&[("today", "today"), ("yesterday", "yesterday")], &mut rng);
            let tmpl = pick_tmpl(bank, fam, split, &mut rng);
            let op = "measurement.add";
            let mut args = vec![
                ArgSpec::Raw("metric", metric.to_owned()),
                ArgSpec::Raw("value", val.to_string()),
            ];
            if !centraid_domain::chat::chat_metric(metric)
                .expect("curated metric")
                .timed
            {
                let day = if tmpl.contains("{when}") {
                    when_ir
                } else if tmpl.contains("yesterday") {
                    "yesterday"
                } else {
                    default_day
                };
                args.push(ArgSpec::Raw("day", format!("at('{day}')")));
            }
            let text = fill(tmpl, &[("num", &val.to_string()), ("when", when_txt)]);
            push_s(
                &mut candidates,
                &mut rng,
                Slice::S4,
                wi,
                text,
                TargetSpec::Do { op, args },
                op,
            );
        }
    }

    if is_train {
        for _ in 0..rc(50, 4) {
            let wi = pick_w(&mut rng);
            let val = 58usize + rng.gen_range(28);
            let (when_txt, when_ir) = *pick(WEIGHT_TIMES, &mut rng);
            let tmpl = pick_tmpl(bank, "reading_weight_at", Split::Train, &mut rng);
            let text = fill(tmpl, &[("num", &val.to_string()), ("when", when_txt)]);
            push_s(
                &mut candidates,
                &mut rng,
                Slice::S4,
                wi,
                text,
                TargetSpec::Do {
                    op: "measurement.add",
                    args: vec![
                        ArgSpec::Raw("metric", "weight_kg".to_owned()),
                        ArgSpec::Raw("value", val.to_string()),
                        ArgSpec::Raw("at", format!("at('{when_ir}')")),
                    ],
                },
                "reading_weight_at",
            );
        }
    }

    for _ in 0..rc(130, 10) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let lists: Vec<_> = w
            .spec
            .notes
            .iter()
            .filter(|n| !n.trashed && !n.checklist_items.is_empty())
            .collect();
        if lists.is_empty() {
            continue;
        }
        let nt = lists[rng.gen_range(lists.len())];
        let Some(nt_item) = w.entities.by_key.get(&nt.key).cloned() else {
            continue;
        };
        let it_txt = *pick(NEW_ITEMS, &mut rng);
        let t = *pick(new_tasks, &mut rng);
        let (when_txt, when_ir) = *pick(REL_WHENS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "multi_note_and_task", split, &mut rng),
            &[
                ("item", it_txt),
                ("nt", nt.title.as_str()),
                ("t", t),
                ("when", when_txt),
            ],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::MultiDo(vec![
                StepSpec {
                    op: "note.append",
                    args: vec![
                        ArgSpec::EntityRef {
                            field: "id",
                            kind: "note",
                            item: nt_item,
                            fallback_name: Some(nt.title.to_owned()),
                        },
                        ArgSpec::Raw("items", writes::items([it_txt])),
                    ],
                },
                StepSpec {
                    op: "task.add",
                    args: vec![
                        ArgSpec::Raw("title", sq(t)),
                        ArgSpec::Raw("due", format!("at('{when_ir}')")),
                    ],
                },
            ]),
            "multi_note_and_task",
        );
    }

    for _ in 0..rc(130, 9) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let shop = *pick(
            &[
                w.spec.cafe_name.as_str(),
                w.spec.grocery_shop.as_str(),
                w.spec.freq_shop.as_str(),
                w.spec.pharmacy_shop.as_str(),
            ],
            &mut rng,
        );
        let base_val = if w.spec.currency == "INR" {
            150 + rng.gen_range(1800)
        } else {
            10 + rng.gen_range(120)
        };
        let (raw_amt, clean_amt) = amt_text(&w.spec, base_val, &mut rng);
        let t = *pick(new_tasks, &mut rng);
        let (when_txt, when_ir) = *pick(REL_WHENS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "multi_txn_and_task", split, &mut rng),
            &[
                ("amt", &raw_amt),
                ("shop", shop),
                ("t", t),
                ("when", when_txt),
            ],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::MultiDo(vec![
                StepSpec {
                    op: "txn.add",
                    args: vec![
                        ArgSpec::Raw("title", sq(shop)),
                        ArgSpec::Raw("amount", clean_amt),
                        ArgSpec::Raw("flow", "out".to_owned()),
                    ],
                },
                StepSpec {
                    op: "task.add",
                    args: vec![
                        ArgSpec::Raw("title", sq(t)),
                        ArgSpec::Raw("due", format!("at('{when_ir}')")),
                    ],
                },
            ]),
            "multi_txn_and_task",
        );
    }

    for _ in 0..rc(240, 18) {
        let wi = pick_w(&mut rng);
        let (cat_txt, cat_ir) = *pick(CATS, &mut rng);
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "read_txn_sum_month", split, &mut rng),
            &[("cat", cat_txt), ("month", m_disp)],
        );
        let filter = format!(
            "flow = 'out' AND about({}) AND during('{m_canon}')",
            sq(cat_ir)
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(select_where("sum(amount)", "txn", &filter)),
            "read_txn_sum_month",
        );
    }

    for _ in 0..rc(215, 18) {
        let wi = pick_w(&mut rng);
        let (cat_txt, cat_ir) = *pick(CATS, &mut rng);
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "read_txn_list_month", split, &mut rng),
            &[("cat", cat_txt), ("month", m_disp)],
        );
        let filter = format!(
            "flow = 'out' AND about({}) AND during('{m_canon}')",
            sq(cat_ir)
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(select_where("*", "txn", &filter)),
            "read_txn_list_month",
        );
    }

    for _ in 0..rc(160, 14) {
        let wi = pick_w(&mut rng);
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "read_txn_sum_all_month", split, &mut rng),
            &[("month", m_disp)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "sum(amount)",
                "txn",
                &format!("flow = 'out' AND during('{m_canon}')"),
            )),
            "read_txn_sum_all_month",
        );
    }

    for _ in 0..rc(130, 13) {
        let wi = pick_w(&mut rng);
        let i1 = rng.gen_range(CATS.len());
        let mut i2 = (i1 + 1 + rng.gen_range(CATS.len() - 1)) % CATS.len();
        if CATS[i1].1 == CATS[i2].1 {
            i2 = (i2 + 1) % CATS.len();
        }
        let (c1_t, c1_ir) = CATS[i1];
        let (c2_t, c2_ir) = CATS[i2];
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "read_txn_or_cats", split, &mut rng),
            &[("cat1", c1_t), ("cat2", c2_t), ("month", m_disp)],
        );
        let filter = format!(
            "flow = 'out' AND (about({}) OR about({})) AND during('{m_canon}')",
            sq(c1_ir),
            sq(c2_ir)
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(select_where("*", "txn", &filter)),
            "read_txn_or_cats",
        );
    }

    for _ in 0..rc(140, 14) {
        let wi = pick_w(&mut rng);
        let (cat_txt, cat_ir) = *pick(CATS, &mut rng);
        let n_mo = *pick(&[2usize, 3, 4, 6], &mut rng);
        let tmpl = pick_tmpl(bank, "read_txn_last_n_months", split, &mut rng);
        let text = fill(tmpl, &[("cat", cat_txt), ("n", &n_mo.to_string())]);
        let filter = if tmpl.contains("{cat}") {
            format!(
                "flow = 'out' AND about({}) AND during('last {n_mo} months')",
                sq(cat_ir)
            )
        } else {
            format!("flow = 'out' AND during('last {n_mo} months')")
        };
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Fixed(select_where("sum(amount)", "txn", &filter)),
            "read_txn_last_n_months",
        );
    }

    for _ in 0..rc(280, 18) {
        let wi = pick_w(&mut rng);
        let (cat_txt, cat_ir) = *pick(CATS, &mut rng);
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let tmpl = pick_tmpl(bank, "read_txn_since_month", split, &mut rng);
        let text = fill(tmpl, &[("cat", cat_txt), ("month", m_disp)]);
        let filter = if tmpl.contains("{cat}") {
            format!(
                "flow = 'out' AND about({}) AND during('since {m_canon}')",
                sq(cat_ir)
            )
        } else {
            format!("flow = 'out' AND during('since {m_canon}')")
        };
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Fixed(select_where("sum(amount)", "txn", &filter)),
            "read_txn_since_month",
        );
    }

    for _ in 0..rc(110, 12) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let acct = w.entities.account_ids[rng.gen_range(w.entities.account_ids.len())].clone();
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let tmpl = pick_tmpl(bank, "read_txn_account_list", split, &mut rng);
        let text = fill(tmpl, &[("acct", &acct.title), ("month", m_disp)]);
        let filter = if tmpl.contains("{month}") {
            format!(
                "account_id = ref({}) AND during('{m_canon}')",
                sq(&acct.title)
            )
        } else {
            format!("account_id = ref({})", sq(&acct.title))
        };
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::Fixed(select_where("*", "txn", &filter)),
            "read_txn_account_list",
        );
    }

    for _ in 0..rc(100, 11) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let acct = w.entities.account_ids[rng.gen_range(w.entities.account_ids.len())].clone();
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let tmpl = pick_tmpl(bank, "read_txn_account_sum", split, &mut rng);
        let text = fill(tmpl, &[("acct", &acct.title), ("month", m_disp)]);
        let filter = if tmpl.contains("{month}") {
            format!(
                "flow = 'out' AND account_id = ref({}) AND during('{m_canon}')",
                sq(&acct.title)
            )
        } else {
            format!("flow = 'out' AND account_id = ref({})", sq(&acct.title))
        };
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(select_where("sum(amount)", "txn", &filter)),
            "read_txn_account_sum",
        );
    }

    for _ in 0..rc(110, 12) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let shop = *pick(
            &[
                w.spec.cafe_name.as_str(),
                w.spec.grocery_shop.as_str(),
                w.spec.freq_shop.as_str(),
                w.spec.fuel_shop.as_str(),
                w.spec.utility_shop.as_str(),
                w.spec.pharmacy_shop.as_str(),
            ],
            &mut rng,
        );
        let text = fill(
            pick_tmpl(bank, "read_txn_shop_list", split, &mut rng),
            &[("shop", shop)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(select_where("*", "txn", &format!("about({})", sq(shop)))),
            "read_txn_shop_list",
        );
    }

    for _ in 0..rc(110, 12) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let shop = *pick(
            &[
                w.spec.cafe_name.as_str(),
                w.spec.grocery_shop.as_str(),
                w.spec.freq_shop.as_str(),
                w.spec.fuel_shop.as_str(),
                w.spec.utility_shop.as_str(),
                w.spec.pharmacy_shop.as_str(),
            ],
            &mut rng,
        );
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let tmpl = pick_tmpl(bank, "read_txn_shop_sum", split, &mut rng);
        let text = fill(tmpl, &[("shop", shop), ("month", m_disp)]);
        let filter = if tmpl.contains("{month}") {
            format!(
                "flow = 'out' AND about({}) AND during('{m_canon}')",
                sq(shop)
            )
        } else {
            format!("flow = 'out' AND about({})", sq(shop))
        };
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(select_where("sum(amount)", "txn", &filter)),
            "read_txn_shop_sum",
        );
    }

    for (fam, order) in [
        ("read_txn_biggest_cat", "DESC"),
        ("read_txn_smallest_cat", "ASC"),
    ] {
        for _ in 0..rc(110, 11) {
            let wi = pick_w(&mut rng);
            let (cat_txt, cat_ir) = *pick(CATS, &mut rng);
            let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
            let text = fill(
                pick_tmpl(bank, fam, split, &mut rng),
                &[("cat", cat_txt), ("month", m_disp)],
            );
            let filter = format!(
                "flow = 'out' AND about({}) AND during('{m_canon}') ORDER BY amount {order} LIMIT 1",
                sq(cat_ir)
            );
            push_s(
                &mut candidates,
                &mut rng,
                Slice::S3,
                wi,
                text,
                TargetSpec::Fixed(select_where("*", "txn", &filter)),
                fam,
            );
        }
    }

    for _ in 0..rc(95, 10) {
        let wi = pick_w(&mut rng);
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "read_txn_biggest_overall", split, &mut rng),
            &[("month", m_disp)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "*",
                "txn",
                &format!("flow = 'out' AND during('{m_canon}') ORDER BY amount DESC LIMIT 1"),
            )),
            "read_txn_biggest_overall",
        );
    }

    for (fam, agg) in [
        ("read_txn_most_often", "title, count(*)"),
        ("read_txn_most_money", "title, sum(amount)"),
    ] {
        for _ in 0..rc(110, 12) {
            let wi = pick_w(&mut rng);
            let (cat_txt, cat_ir) = *pick(CATS, &mut rng);
            let tmpl = pick_tmpl(bank, fam, split, &mut rng);
            let text = fill(tmpl, &[("cat", cat_txt)]);
            let filter = if tmpl.contains("{cat}") {
                format!("flow = 'out' AND about({}) GROUP BY title", sq(cat_ir))
            } else {
                "flow = 'out' GROUP BY title".to_owned()
            };
            push_s(
                &mut candidates,
                &mut rng,
                Slice::S3,
                wi,
                text,
                TargetSpec::Fixed(select_where(agg, "txn", &filter)),
                fam,
            );
        }
    }

    for _ in 0..rc(60, 6) {
        let wi = pick_w(&mut rng);
        let text = pick_tmpl(bank, "read_txn_uncat", split, &mut rng).to_owned();
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(select_where("*", "txn", "category_id IS NULL")),
            true,
            "read_txn_uncat",
        );
    }

    for _ in 0..rc(160, 16) {
        let wi = pick_w(&mut rng);
        let (cat_txt, cat_ir) = *pick(CATS, &mut rng);
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let tmpl = pick_tmpl(bank, "read_budget_headroom", split, &mut rng);
        let text = fill(tmpl, &[("cat", cat_txt), ("month", m_disp)]);
        let filter = if tmpl.contains("{month}") {
            format!("category_id = ref({}) AND during('{m_canon}')", sq(cat_ir))
        } else {
            format!("category_id = ref({})", sq(cat_ir))
        };
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(select_where("remaining", "budget", &filter)),
            "read_budget_headroom",
        );
    }

    for _ in 0..rc(200, 14) {
        let wi = pick_w(&mut rng);
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let tmpl = pick_tmpl(bank, "read_budget_over", split, &mut rng);
        let text = fill(tmpl, &[("month", m_disp)]);
        let when_ir = if tmpl.contains("{month}") {
            m_canon
        } else {
            "this month"
        };
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "*",
                "budget",
                &format!("remaining < 0 AND during('{when_ir}')"),
            )),
            "read_budget_over",
        );
    }

    for (fam, table) in [
        ("read_accounts_list", "account"),
        ("read_categories_list", "category"),
        ("read_rules_list", "rule"),
        ("read_albums_all", "album"),
        ("read_notebooks_all", "notebook"),
        ("read_folders_all", "folder"),
        ("read_lists_all", "task_list"),
    ] {
        for _ in 0..rc(60, 6) {
            let wi = pick_w(&mut rng);
            let text = pick_tmpl(bank, fam, split, &mut rng).to_owned();
            push_rep(
                &mut candidates,
                &mut rng,
                Slice::S1,
                wi,
                text,
                TargetSpec::Fixed(select_cols("*", table)),
                true,
                fam,
            );
        }
    }

    for _ in 0..rc(80, 8) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let acct = w.entities.account_ids[rng.gen_range(w.entities.account_ids.len())].clone();
        let text = fill(
            pick_tmpl(bank, "read_account_detail", split, &mut rng),
            &[("acct", &acct.title)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "*",
                "account",
                &format!("about({})", sq(&acct.title)),
            )),
            "read_account_detail",
        );
    }

    for _ in 0..rc(380, 24) {
        let wi = pick_w(&mut rng);
        let (when_txt, when_ir) = *pick(REL_WHENS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "read_events_when", split, &mut rng),
            &[("when", when_txt)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Fixed(select_where("*", "event", &format!("during('{when_ir}')"))),
            "read_events_when",
        );
    }

    for _ in 0..rc(200, 15) {
        let wi = pick_w(&mut rng);
        let (wd_disp, wd_ir) = *pick(WEEKDAYS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "read_events_future_wd", split, &mut rng),
            &[("wd", wd_disp)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "*",
                "event",
                &format!("during('next {wd_ir}')"),
            )),
            "read_events_future_wd",
        );
    }

    for _ in 0..rc(165, 13) {
        let wi = pick_w(&mut rng);
        let wd_pool: Vec<usize> = match split {
            Split::Train => (0..WEEKDAYS.len()).collect(),
            Split::Val => (0..WEEKDAYS.len()).filter(|i| i % 2 == 0).collect(),
            Split::Test => (0..WEEKDAYS.len()).filter(|i| i % 2 == 1).collect(),
        };
        let (wd_disp, wd_ir) = WEEKDAYS[*pick(&wd_pool, &mut rng)];
        let text = fill(
            pick_tmpl(bank, "read_events_past_wd", split, &mut rng),
            &[("wd", wd_disp)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "*",
                "event",
                &format!("during('last {wd_ir}')"),
            )),
            "read_events_past_wd",
        );
    }

    let wd_pairs_for_split = |sp: Split| -> Vec<(usize, usize)> {
        let mut all_pairs = Vec::new();
        for a in 0..WEEKDAYS.len() {
            for b in (a + 1)..WEEKDAYS.len() {
                all_pairs.push((a, b));
            }
        }
        match sp {
            Split::Train => all_pairs.into_iter().take(15).collect(),
            Split::Val => all_pairs.into_iter().skip(15).take(3).collect(),
            Split::Test => all_pairs.into_iter().skip(18).collect(),
        }
    };
    let ev_wd_pairs = wd_pairs_for_split(split);
    for _ in 0..rc(190, 15) {
        let wi = pick_w(&mut rng);
        let (mut i1, mut i2) = *pick(&ev_wd_pairs, &mut rng);
        if rng.gen_range(2) == 0 {
            std::mem::swap(&mut i1, &mut i2);
        }
        let (w1_d, w1_ir) = WEEKDAYS[i1];
        let (w2_d, w2_ir) = WEEKDAYS[i2];
        let text = fill(
            pick_tmpl(bank, "read_events_or_days", split, &mut rng),
            &[("wd1", w1_d), ("wd2", w2_d)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "*",
                "event",
                &format!("during('next {w1_ir}') OR during('next {w2_ir}')"),
            )),
            "read_events_or_days",
        );
    }

    for _ in 0..rc(60, 6) {
        let wi = pick_w(&mut rng);
        let text = pick_tmpl(bank, "read_events_weekend_after_next", split, &mut rng).to_owned();
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Fixed(select_where("*", "event", "during('weekend after next')")),
            true,
            "read_events_weekend_after_next",
        );
    }

    for _ in 0..rc(150, 12) {
        let wi = pick_w(&mut rng);
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let day = 1 + rng.gen_range(28);
        let (d_disp, d_ir) = month_day_surface(m_disp, m_canon, day, &mut rng);
        let text = fill(
            pick_tmpl(bank, "read_events_month_day", split, &mut rng),
            &[("date", d_disp.as_str())],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Fixed(select_where("*", "event", &format!("during('{d_ir}')"))),
            "read_events_month_day",
        );
    }

    for _ in 0..rc(120, 10) {
        let wi = pick_w(&mut rng);
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "read_events_month", split, &mut rng),
            &[("month", m_disp)],
        );
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Fixed(select_where("*", "event", &format!("during('{m_canon}')"))),
            true,
            "read_events_month",
        );
    }

    for _ in 0..rc(120, 10) {
        let wi = pick_w(&mut rng);
        let (wd_disp, wd_ir) = *pick(WEEKDAYS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "read_events_bare_wd", split, &mut rng),
            &[("wd", wd_disp)],
        );
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Fixed(select_where("*", "event", &format!("during('{wd_ir}')"))),
            true,
            "read_events_bare_wd",
        );
    }

    const EV_POD_WHENS: &[(&str, &str)] = &[
        ("Friday night", "friday night"),
        ("tomorrow morning", "tomorrow morning"),
        ("Wednesday evening", "wednesday evening"),
        ("tonight", "tonight"),
        ("Thursday afternoon", "thursday afternoon"),
        ("Saturday morning", "saturday morning"),
        ("Sunday evening", "sunday evening"),
        ("Monday morning", "monday morning"),
        ("Tuesday afternoon", "tuesday afternoon"),
        ("last night", "last night"),
    ];
    for _ in 0..rc(120, 10) {
        let wi = pick_w(&mut rng);
        let (pod_disp, pod_ir) = *pick(EV_POD_WHENS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "read_events_part_of_day", split, &mut rng),
            &[("pod", pod_disp)],
        );
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Fixed(select_where("*", "event", &format!("during('{pod_ir}')"))),
            true,
            "read_events_part_of_day",
        );
    }

    const EV_REL_EXTENDED: &[(&str, &str)] = &[
        ("next week", "next week"),
        ("week after next", "week after next"),
        ("next weekend", "next weekend"),
        ("day after tomorrow", "day after tomorrow"),
        ("day before yesterday", "day before yesterday"),
        ("this year", "this year"),
        ("last year", "last year"),
        ("day after tomorrow", "day after tomorrow"),
        ("next week", "next week"),
    ];
    for r_idx in 0..rc(450, 34) {
        let wi = pick_w(&mut rng);
        let (when_txt, when_ir) = EV_REL_EXTENDED[r_idx % EV_REL_EXTENDED.len()];
        let text = fill(
            pick_tmpl(bank, "read_events_rel_extended", split, &mut rng),
            &[("when", when_txt)],
        );
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Fixed(select_where("*", "event", &format!("during('{when_ir}')"))),
            true,
            "read_events_rel_extended",
        );
    }

    for _ in 0..rc(105, 9) {
        let wi = pick_w(&mut rng);
        let day = 1 + rng.gen_range(28);
        let ord_disp = format!("the {}", ordinal_day(day));
        let text = fill(
            pick_tmpl(bank, "read_events_day_n", split, &mut rng),
            &[("ord", ord_disp.as_str())],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Fixed(select_where("*", "event", &format!("during('day {day}')"))),
            "read_events_day_n",
        );
    }

    for _ in 0..rc(220, 16) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let people: Vec<_> = w
            .spec
            .people
            .iter()
            .filter(|p| !p.trashed && !p.title.starts_with(&w.spec.twin_first))
            .collect();
        let p = people[rng.gen_range(people.len())];
        let Some(item) = w.entities.by_key.get(&p.key).cloned() else {
            continue;
        };
        let p_surf = if is_train && rng.gen_range(2) == 0 {
            p.given.as_str()
        } else {
            p.title.as_str()
        };
        let text = fill(
            pick_tmpl(bank, "read_events_with_person", split, &mut rng),
            &[("p", p_surf)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::SelectMatch {
                table: "event",
                cols: "*",
                kind: "person",
                item,
                template: "with_person = ref({h})".to_owned(),
                fallback_ref_in_text: Some(p_surf.to_owned()),
            },
            "read_events_with_person",
        );
    }

    for r_idx in 0..rc(105, 10) {
        let wi = pick_w(&mut rng);
        let base_text = pick_tmpl(bank, "read_events_repeating", split, &mut rng);
        let (text, filter) = if r_idx % 5 < 3 {
            let (when_txt, when_ir) = *pick(
                &[
                    ("this week", "this week"),
                    ("this month", "this month"),
                    ("next month", "next month"),
                ],
                &mut rng,
            );
            (
                append_before_punct(base_text, when_txt),
                format!("repeating = true AND during('{when_ir}')"),
            )
        } else {
            (base_text.to_owned(), "repeating = true".to_owned())
        };
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Fixed(select_where("*", "event", &filter)),
            true,
            "read_events_repeating",
        );
    }
    for _ in 0..rc(60, 6) {
        let wi = pick_w(&mut rng);
        let text = pick_tmpl(bank, "read_events_nonrepeat", split, &mut rng).to_owned();
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "*",
                "event",
                "repeating = false AND during('this month')",
            )),
            true,
            "read_events_nonrepeat",
        );
    }

    for _ in 0..rc(160, 14) {
        let wi = pick_w(&mut rng);
        let (when_txt, when_ir) = *pick(REL_TIMED_WHENS, &mut rng);
        let (tm_txt, tm_ir) = *pick(TIMES, &mut rng);
        let ev = *pick(new_events, &mut rng);
        let text = fill(
            pick_tmpl(bank, "read_free_at", split, &mut rng),
            &[("ev", ev), ("when", when_txt), ("time", tm_txt)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Fixed(select_scalar(&format!("free_at('{when_ir} {tm_ir}')"))),
            "read_free_at",
        );
    }

    for _ in 0..rc(125, 12) {
        let wi = pick_w(&mut rng);
        let (when_txt, when_ir) = *pick(REL_TIMED_WHENS, &mut rng);
        let (tm_txt, tm_ir) = *pick(TIMES, &mut rng);
        let text = fill(
            pick_tmpl(bank, "read_clashes_at", split, &mut rng),
            &[("when", when_txt), ("time", tm_txt)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Fixed(select_scalar(&format!("clashes_at('{when_ir} {tm_ir}')"))),
            "read_clashes_at",
        );
    }

    for _ in 0..rc(150, 12) {
        let wi = pick_w(&mut rng);
        let hrs = *pick(&[1usize, 2, 3, 4, 5, 6], &mut rng);
        let tmpl = pick_tmpl(bank, "read_free_in_hours", split, &mut rng);
        let text = fill(tmpl, &[("n", &hrs.to_string())]);
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Fixed(select_scalar(&format!("free_at('in {hrs} hours')"))),
            "read_free_in_hours",
        );
    }

    for _ in 0..rc(185, 16) {
        let wi = pick_w(&mut rng);
        let (when_txt, when_ir) = *pick(REL_WHENS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "read_tasks_due_when", split, &mut rng),
            &[("when", when_txt)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "*",
                "task",
                &format!("status = 'open' AND during('{when_ir}')"),
            )),
            "read_tasks_due_when",
        );
    }

    for _ in 0..rc(140, 13) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let lst = w.entities.list_ids[rng.gen_range(w.entities.list_ids.len())].clone();
        let text = fill(
            pick_tmpl(bank, "read_tasks_in_list", split, &mut rng),
            &[("list", &lst.title)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::SelectMatch {
                table: "task",
                cols: "*",
                kind: "task_list",
                item: lst.clone(),
                template: "status = 'open' AND parent_id = ref({h})".to_owned(),
                fallback_ref_in_text: Some(lst.title),
            },
            "read_tasks_in_list",
        );
    }

    for (fam, filter, cnt_tr, cnt_ev) in [
        ("read_tasks_open", "status = 'open'", 60, 6),
        ("read_tasks_done", "status = 'done'", 60, 6),
        (
            "read_tasks_overdue",
            "status = 'open' AND during('overdue')",
            70,
            7,
        ),
        (
            "read_tasks_priority",
            "status = 'open' AND priority = 1",
            195,
            13,
        ),
        ("read_tasks_starred", "starred = true", 60, 6),
    ] {
        for _ in 0..rc(cnt_tr, cnt_ev) {
            let wi = pick_w(&mut rng);
            let text = pick_tmpl(bank, fam, split, &mut rng).to_owned();
            push_rep(
                &mut candidates,
                &mut rng,
                Slice::S1,
                wi,
                text,
                TargetSpec::Fixed(select_where("*", "task", filter)),
                true,
                fam,
            );
        }
    }

    for r_idx in 0..rc(105, 10) {
        let wi = pick_w(&mut rng);
        let base_text = pick_tmpl(bank, "read_tasks_repeating", split, &mut rng);
        let (text, filter) = if r_idx % 5 < 3 {
            let (when_txt, when_ir) = *pick(
                &[
                    ("this week", "this week"),
                    ("this month", "this month"),
                    ("next month", "next month"),
                ],
                &mut rng,
            );
            (
                append_before_punct(base_text, when_txt),
                format!("repeating = true AND during('{when_ir}')"),
            )
        } else {
            (base_text.to_owned(), "repeating = true".to_owned())
        };
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Fixed(select_where("*", "task", &filter)),
            true,
            "read_tasks_repeating",
        );
    }

    for _ in 0..rc(48, 6) {
        let wi = pick_w(&mut rng);
        let text = pick_tmpl(bank, "read_tasks_trashed", split, &mut rng).to_owned();
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S8,
            wi,
            text,
            TargetSpec::Fixed("CLARIFY()".to_owned()),
            false,
            "clarify_trashed_read",
        );
    }

    for _ in 0..rc(170, 14) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let Some(menu_item) = w.entities.by_key.get("cafe_menu").cloned() else {
            continue;
        };
        let text = fill(
            pick_tmpl(bank, "read_cafe_menu", split, &mut rng),
            &[
                ("cafe", w.spec.cafe_name.as_str()),
                ("cafe_item", w.spec.cafe_menu_item.as_str()),
            ],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::SelectMatch {
                table: "document",
                cols: "*",
                kind: "document",
                item: menu_item,
                template: "about({h})".to_owned(),
                fallback_ref_in_text: Some(w.spec.cafe_name.to_owned()),
            },
            "read_cafe_menu",
        );
    }

    for _ in 0..rc(130, 12) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let docs: Vec<_> = w.spec.docs.iter().filter(|d| !d.trashed).collect();
        let doc = docs[rng.gen_range(docs.len())];
        let Some(item) = w.entities.by_key.get(&doc.key).cloned() else {
            continue;
        };
        let topic = *pick(LEASE_TOPICS, &mut rng);
        let surface = partial_ref(&doc.title, &mut rng, is_train);
        let text = fill(
            pick_tmpl(bank, "read_doc_detail", split, &mut rng),
            &[("doc", &surface), ("topic", topic)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::SelectMatch {
                table: "document",
                cols: "*",
                kind: "document",
                item,
                template: "about({h})".to_owned(),
                fallback_ref_in_text: Some(surface.clone()),
            },
            "read_doc_detail",
        );
    }

    for _ in 0..rc(110, 10) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let docs: Vec<_> = w.spec.docs.iter().filter(|d| !d.trashed).collect();
        let doc = docs[rng.gen_range(docs.len())];
        let Some(item) = w.entities.by_key.get(&doc.key).cloned() else {
            continue;
        };
        let surface = partial_ref(&doc.title, &mut rng, is_train);
        let text = fill(
            pick_tmpl(bank, "read_doc_lookup", split, &mut rng),
            &[("doc", &surface)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::SelectMatch {
                table: "document",
                cols: "*",
                kind: "document",
                item,
                template: "about({h})".to_owned(),
                fallback_ref_in_text: Some(surface.clone()),
            },
            "read_doc_lookup",
        );
    }

    for _ in 0..rc(95, 9) {
        let wi = pick_w(&mut rng);
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let tmpl = pick_tmpl(bank, "read_docs_expiring", split, &mut rng);
        let text = fill(tmpl, &[("month", m_disp)]);
        let filter = if tmpl.contains("{month}") {
            format!("expires_on IS NOT NULL AND during('{m_canon}')")
        } else {
            "expires_on IS NOT NULL".to_owned()
        };
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::Fixed(select_where("*", "document", &filter)),
            "read_docs_expiring",
        );
    }

    for (fam, cols) in [
        ("read_docs_in_folder", "*"),
        ("read_docs_count_folder", "count(*)"),
    ] {
        for _ in 0..rc(100, 10) {
            let wi = pick_w(&mut rng);
            let w = &worlds[wi];
            let fld = w.entities.folder_ids[rng.gen_range(w.entities.folder_ids.len())].clone();
            let text = fill(
                pick_tmpl(bank, fam, split, &mut rng),
                &[("folder", &fld.title)],
            );
            push_s(
                &mut candidates,
                &mut rng,
                Slice::S1,
                wi,
                text,
                TargetSpec::SelectMatch {
                    table: "document",
                    cols,
                    kind: "folder",
                    item: fld.clone(),
                    template: "parent_id = ref({h})".to_owned(),
                    fallback_ref_in_text: Some(fld.title),
                },
                fam,
            );
        }
    }

    for _ in 0..rc(115, 12) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let nb = w.entities.notebook_ids[rng.gen_range(w.entities.notebook_ids.len())].clone();
        let text = fill(
            pick_tmpl(bank, "read_notes_in_notebook", split, &mut rng),
            &[("nb", &nb.title)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::SelectMatch {
                table: "note",
                cols: "*",
                kind: "notebook",
                item: nb.clone(),
                template: "parent_id = ref({h})".to_owned(),
                fallback_ref_in_text: Some(nb.title),
            },
            "read_notes_in_notebook",
        );
    }

    for _ in 0..rc(240, 18) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let (item, raw_title) = if !w.entities.bg_note_ids.is_empty() && rng.gen_range(3) == 0 {
            let it = w.entities.bg_note_ids[rng.gen_range(w.entities.bg_note_ids.len())].clone();
            let t = it.title.clone();
            (it, t)
        } else {
            let notes: Vec<_> = w.spec.notes.iter().filter(|n| !n.trashed).collect();
            let nt = notes[rng.gen_range(notes.len())];
            let Some(it) = w.entities.by_key.get(&nt.key).cloned() else {
                continue;
            };
            (it, nt.title.to_owned())
        };
        let topic = *pick(PLANT_TOPICS, &mut rng);
        let surface = partial_ref(&raw_title, &mut rng, is_train);
        let text = fill(
            pick_tmpl(bank, "read_note_lookup", split, &mut rng),
            &[("nt", &surface), ("topic", topic)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::SelectMatch {
                table: "note",
                cols: "*",
                kind: "note",
                item,
                template: "about({h})".to_owned(),
                fallback_ref_in_text: Some(surface.clone()),
            },
            "read_note_lookup",
        );
    }

    const NOTE_FACT_TOPICS: &[&str] = &[
        "oven temp",
        "baking time",
        "ingredient ratios",
        "watering schedule",
        "sunlight needs",
        "misting frequency",
        "fertilizer notes",
        "packing list",
        "next steps",
        "chapter summary",
        "measurements",
        "checklist items",
        "key takeaways",
        "paint code",
        "dosage notes",
        "follow-up items",
    ];
    for _ in 0..rc(220, 16) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let (item, raw_title) = if !w.entities.bg_note_ids.is_empty() && rng.gen_range(2) == 0 {
            let it = w.entities.bg_note_ids[rng.gen_range(w.entities.bg_note_ids.len())].clone();
            let t = it.title.clone();
            (it, t)
        } else {
            let notes: Vec<_> = w.spec.notes.iter().filter(|n| !n.trashed).collect();
            let nt = notes[rng.gen_range(notes.len())];
            let Some(it) = w.entities.by_key.get(&nt.key).cloned() else {
                continue;
            };
            (it, nt.title.to_owned())
        };
        let topic = *pick(NOTE_FACT_TOPICS, &mut rng);
        let surface = partial_ref(&raw_title, &mut rng, is_train);
        let text = fill(
            pick_tmpl(bank, "read_note_fact_lookup", split, &mut rng),
            &[("nt", &surface), ("topic", topic)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::SelectMatch {
                table: "note",
                cols: "*",
                kind: "note",
                item,
                template: "about({h})".to_owned(),
                fallback_ref_in_text: Some(surface.clone()),
            },
            "read_note_fact_lookup",
        );
    }

    for _ in 0..rc(180, 14) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let (item, raw_title) = if !w.entities.bg_note_ids.is_empty() && rng.gen_range(2) == 0 {
            let it = w.entities.bg_note_ids[rng.gen_range(w.entities.bg_note_ids.len())].clone();
            let t = it.title.clone();
            (it, t)
        } else {
            let notes: Vec<_> = w.spec.notes.iter().filter(|n| !n.trashed).collect();
            let nt = notes[rng.gen_range(notes.len())];
            let Some(it) = w.entities.by_key.get(&nt.key).cloned() else {
                continue;
            };
            (it, nt.title.to_owned())
        };
        let surface = partial_ref(&raw_title, &mut rng, is_train);
        let text = fill(
            pick_tmpl(bank, "read_note_topic_lookup", split, &mut rng),
            &[("nt", &surface)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::SelectMatch {
                table: "note",
                cols: "*",
                kind: "note",
                item,
                template: "about({h})".to_owned(),
                fallback_ref_in_text: Some(surface.clone()),
            },
            "read_note_topic_lookup",
        );
    }

    for _ in 0..rc(60, 6) {
        let wi = pick_w(&mut rng);
        let text = pick_tmpl(bank, "read_notes_starred", split, &mut rng).to_owned();
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::Fixed(select_where("*", "note", "starred = true")),
            true,
            "read_notes_starred",
        );
    }

    for _ in 0..rc(140, 12) {
        let wi = pick_w(&mut rng);
        let (wd_disp, wd_ir) = *pick(WEEKDAYS, &mut rng);
        let (when_txt, when_ir) = pick(
            &[
                ("today", "today".to_owned()),
                ("yesterday", "yesterday".to_owned()),
                ("this week", "this week".to_owned()),
                ("last week", "last week".to_owned()),
                ("last month", "last month".to_owned()),
                (wd_disp, format!("last {wd_ir}")),
            ],
            &mut rng,
        )
        .clone();
        let text = fill(
            pick_tmpl(bank, "read_journal_when", split, &mut rng),
            &[("when", when_txt)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "*",
                "note",
                &format!("journal_on IS NOT NULL AND during('{when_ir}')"),
            )),
            "read_journal_when",
        );
    }

    for _ in 0..rc(145, 12) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let alb = w.entities.album_ids[rng.gen_range(w.entities.album_ids.len())].clone();
        let text = fill(
            pick_tmpl(bank, "read_photos_album", split, &mut rng),
            &[("album", &alb.title)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::SelectMatch {
                table: "photo",
                cols: "*",
                kind: "album",
                item: alb.clone(),
                template: "album_id = ref({h})".to_owned(),
                fallback_ref_in_text: Some(alb.title),
            },
            "read_photos_album",
        );
    }

    for _ in 0..rc(170, 12) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let people: Vec<_> = w
            .spec
            .people
            .iter()
            .filter(|p| !p.trashed && !p.title.starts_with(&w.spec.twin_first))
            .collect();
        let p = people[rng.gen_range(people.len())];
        let Some(item) = w.entities.by_key.get(&p.key).cloned() else {
            continue;
        };
        let p_surf = if is_train && rng.gen_range(2) == 0 {
            p.given.as_str()
        } else {
            p.title.as_str()
        };
        let text = fill(
            pick_tmpl(bank, "read_photos_person", split, &mut rng),
            &[("p", p_surf)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::SelectMatch {
                table: "photo",
                cols: "*",
                kind: "person",
                item,
                template: "with_person = ref({h})".to_owned(),
                fallback_ref_in_text: Some(p_surf.to_owned()),
            },
            "read_photos_person",
        );
    }

    for _ in 0..rc(135, 11) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let pl = w.entities.place_ids[rng.gen_range(w.entities.place_ids.len())].clone();
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let tmpl = pick_tmpl(bank, "read_photos_place", split, &mut rng);
        let text = fill(tmpl, &[("place", &pl.title), ("when", m_disp)]);
        let template = if tmpl.contains("{when}") {
            format!("place_id = ref({{h}}) AND during('{m_canon}')")
        } else {
            "place_id = ref({h})".to_owned()
        };
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::SelectMatch {
                table: "photo",
                cols: "*",
                kind: "place",
                item: pl.clone(),
                template,
                fallback_ref_in_text: Some(pl.title),
            },
            "read_photos_place",
        );
    }

    for _ in 0..rc(185, 15) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let text = fill(
            pick_tmpl(bank, "read_vault_topic", split, &mut rng),
            &[("trip", w.spec.trip_name.as_str())],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "*",
                "vault",
                &format!("about({})", sq(&w.spec.trip_name)),
            )),
            "read_vault_topic",
        );
    }

    for _ in 0..rc(165, 13) {
        let wi = pick_w(&mut rng);
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "read_birthdays_month", split, &mut rng),
            &[("month", m_disp)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::Fixed(select_where("*", "person", &format!("during('{m_canon}')"))),
            "read_birthdays_month",
        );
    }

    for (fam, filter) in [
        (
            "read_birthdays_upcoming",
            "birthday IS NOT NULL ORDER BY birthday ASC LIMIT 3",
        ),
        ("read_people_starred", "starred = true"),
        ("read_person_reconnect", "reconnect = true"),
    ] {
        for _ in 0..rc(75, 6) {
            let wi = pick_w(&mut rng);
            let text = pick_tmpl(bank, fam, split, &mut rng).to_owned();
            push_rep(
                &mut candidates,
                &mut rng,
                Slice::S1,
                wi,
                text,
                TargetSpec::Fixed(select_where("*", "person", filter)),
                true,
                fam,
            );
        }
    }

    for (fam, use_org) in [
        ("read_person_profile", 0),
        ("read_person_last_contact", 1),
        ("read_person_org", 2),
        ("read_person_role", 3),
    ] {
        for _ in 0..rc(125, 10) {
            let wi = pick_w(&mut rng);
            let w = &worlds[wi];
            let people: Vec<_> = w
                .spec
                .people
                .iter()
                .filter(|p| !p.trashed && !p.title.starts_with(&w.spec.twin_first))
                .collect();
            let p = people[rng.gen_range(people.len())];
            let Some(item) = w.entities.by_key.get(&p.key).cloned() else {
                continue;
            };
            let p_surf = if is_train && rng.gen_range(2) == 0 {
                p.given.as_str()
            } else {
                p.title.as_str()
            };
            let text = fill(
                pick_tmpl(bank, fam, split, &mut rng),
                &[
                    ("p", p_surf),
                    ("org", p.org.as_str()),
                    ("role", p.role.as_str()),
                ],
            );
            let spec = match use_org {
                2 => TargetSpec::Fixed(select_where(
                    "*",
                    "person",
                    &format!("about({})", sq(&p.org)),
                )),
                3 => TargetSpec::Fixed(select_where(
                    "*",
                    "person",
                    &format!("about({})", sq(&p.role)),
                )),
                _ => TargetSpec::SelectMatch {
                    table: "person",
                    cols: "*",
                    kind: "person",
                    item,
                    template: "about({h})".to_owned(),
                    fallback_ref_in_text: Some(p_surf.to_owned()),
                },
            };
            push_s(&mut candidates, &mut rng, Slice::S1, wi, text, spec, fam);
        }
    }

    for (fam, cols, order) in [
        ("read_workout_distance", "sum(distance_m)", ""),
        (
            "read_workout_longest",
            "*",
            " ORDER BY distance_m DESC LIMIT 1",
        ),
        ("read_workouts_list", "*", ""),
    ] {
        for _ in 0..rc(125, 11) {
            let wi = pick_w(&mut rng);
            let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
            let day_n = 1 + rng.gen_range(27);
            let (md_disp, md_ir) = month_day_surface(m_disp, m_canon, day_n, &mut rng);
            let ord_disp = format!("the {}", ordinal_day(day_n));
            let ord_ir = format!("day {day_n}");
            let (when_txt, when_ir) = *pick(
                &[
                    ("this month", "this month"),
                    ("last month", "last month"),
                    ("this week", "this week"),
                    ("this year", "this year"),
                    ("last year", "last year"),
                    ("past 7 days", "past 7 days"),
                    ("past 30 days", "past 30 days"),
                    ("day before yesterday", "day before yesterday"),
                    (m_disp, m_canon),
                    (md_disp.as_str(), md_ir.as_str()),
                    (ord_disp.as_str(), ord_ir.as_str()),
                ],
                &mut rng,
            );
            let tmpl = pick_tmpl(bank, fam, split, &mut rng);
            let text = fill(tmpl, &[("when", when_txt)]);
            let filter = if tmpl.contains("{when}") {
                format!("during('{when_ir}'){order}")
            } else {
                format!("during('this month'){order}")
            };
            push_s(
                &mut candidates,
                &mut rng,
                Slice::S3,
                wi,
                text,
                TargetSpec::Fixed(select_where(cols, "workout", &filter)),
                fam,
            );
        }
    }

    for (fam, metric, agg, cnt_tr, cnt_ev) in [
        ("read_daily_steps", "steps", "sum(value)", 155, 13),
        ("read_daily_sleep", "sleep_min", "avg(value)", 275, 16),
        (
            "read_daily_kcal",
            "active_energy_kcal",
            "sum(value)",
            155,
            13,
        ),
    ] {
        for _ in 0..rc(cnt_tr, cnt_ev) {
            let wi = pick_w(&mut rng);
            let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
            let day_n = 1 + rng.gen_range(27);
            let (md_disp, md_ir) = month_day_surface(m_disp, m_canon, day_n, &mut rng);
            let ord_disp = format!("the {}", ordinal_day(day_n));
            let ord_ir = format!("day {day_n}");
            let (when_txt, when_ir) = *pick(
                &[
                    ("yesterday", "yesterday"),
                    ("today", "today"),
                    ("this week", "this week"),
                    ("last week", "last week"),
                    ("this month", "this month"),
                    ("this year", "this year"),
                    ("last year", "last year"),
                    ("past 7 days", "past 7 days"),
                    ("past 30 days", "past 30 days"),
                    ("day before yesterday", "day before yesterday"),
                    (md_disp.as_str(), md_ir.as_str()),
                    (ord_disp.as_str(), ord_ir.as_str()),
                ],
                &mut rng,
            );
            let tmpl = pick_tmpl(bank, fam, split, &mut rng);
            let text = fill(tmpl, &[("when", when_txt)]);
            let use_when = if tmpl.contains("{when}") {
                when_ir
            } else {
                "this week"
            };
            push_s(
                &mut candidates,
                &mut rng,
                Slice::S3,
                wi,
                text,
                TargetSpec::Fixed(select_where(
                    agg,
                    "measurement",
                    &format!("metric = '{metric}' AND during('{use_when}')"),
                )),
                fam,
            );
        }
    }

    for _ in 0..rc(135, 12) {
        let wi = pick_w(&mut rng);
        let (mut i1, mut i2) = *pick(&ev_wd_pairs, &mut rng);
        if rng.gen_range(2) == 0 {
            std::mem::swap(&mut i1, &mut i2);
        }
        let (w1_d, w1_ir) = WEEKDAYS[i1];
        let (w2_d, w2_ir) = WEEKDAYS[i2];
        let text = fill(
            pick_tmpl(bank, "read_daily_steps_or", split, &mut rng),
            &[("wd1", w1_d), ("wd2", w2_d)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "day, value",
                "measurement",
                &format!("metric = 'steps' AND (during('last {w1_ir}') OR during('last {w2_ir}'))"),
            )),
            "read_daily_steps_or",
        );
    }

    for _ in 0..rc(75, 6) {
        let wi = pick_w(&mut rng);
        let text = pick_tmpl(bank, "read_daily_weight", split, &mut rng).to_owned();
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "value",
                "measurement",
                "metric = 'weight_kg' ORDER BY day DESC LIMIT 1",
            )),
            true,
            "read_daily_weight",
        );
    }

    let span_whens: &[(&str, &str)] = &[
        ("this week", "this week"),
        ("last week", "last week"),
        ("this month", "this month"),
        ("last month", "last month"),
        ("today", "today"),
        ("yesterday", "yesterday"),
    ];
    let metric_words: &[(&str, &str)] = &[
        ("steps", "steps"),
        ("sleep", "sleep_min"),
        ("sleep", "sleep_min"),
        ("active calories", "active_energy_kcal"),
        ("exercise minutes", "exercise_min"),
        ("resting heart rate", "resting_hr_bpm"),
        ("weight", "weight_kg"),
        ("core sleep", "sleep_core_min"),
        ("deep sleep", "sleep_deep_min"),
        ("REM sleep", "sleep_rem_min"),
        ("time awake", "sleep_awake_min"),
        ("time in bed", "sleep_in_bed_min"),
        ("resting calories", "basal_energy_kcal"),
        ("standing hours", "stand_hours"),
        ("flights climbed", "flights_climbed"),
        ("walking and running distance", "distance_walk_run_m"),
        ("lowest heart rate", "lowest_hr_bpm"),
        ("highest heart rate", "highest_hr_bpm"),
        ("water total", "water_total_ml"),
    ];
    let wkinds: &[&str] = &["run", "walk", "ride", "swim", "strength"];
    let acct_types: &[(&str, &str)] = &[
        ("checking", "checking"),
        ("savings", "savings"),
        ("cash", "cash"),
        ("credit card", "credit_card"),
    ];

    for _ in 0..rc(165, 12) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let events: Vec<_> = w
            .spec
            .events
            .iter()
            .filter(|e| !e.trashed && !e.cancelled)
            .collect();
        let ev = events[rng.gen_range(events.len())];
        let Some(item) = w.entities.by_key.get(&ev.key).cloned() else {
            continue;
        };
        let surface = partial_ref(&ev.title, &mut rng, is_train);
        let text = fill(
            pick_tmpl(bank, "read_event_lookup", split, &mut rng),
            &[("ev", &surface)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::SelectMatch {
                table: "event",
                cols: "*",
                kind: "event",
                item,
                template: "about({h})".to_owned(),
                fallback_ref_in_text: Some(surface.clone()),
            },
            "read_event_lookup",
        );
    }

    for _ in 0..rc(150, 12) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let events: Vec<_> = w
            .spec
            .events
            .iter()
            .filter(|e| !e.trashed && !e.cancelled)
            .collect();
        let ev = events[rng.gen_range(events.len())];
        let Some(item) = w.entities.by_key.get(&ev.key).cloned() else {
            continue;
        };
        let surface = partial_ref(&ev.title, &mut rng, is_train);
        let text = fill(
            pick_tmpl(bank, "read_event_next_named", split, &mut rng),
            &[("ev", &surface)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::SelectMatch {
                table: "event",
                cols: "*",
                kind: "event",
                item,
                template: "about({h}) AND starts >= at('today') ORDER BY starts ASC LIMIT 1"
                    .to_owned(),
                fallback_ref_in_text: Some(surface.clone()),
            },
            "read_event_next_named",
        );
    }

    for _ in 0..rc(120, 10) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        if w.entities.place_ids.is_empty() {
            continue;
        }
        let pl = w.entities.place_ids[0].clone();
        let text = fill(
            pick_tmpl(bank, "read_events_at_place", split, &mut rng),
            &[("place", &pl.title)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::SelectMatch {
                table: "event",
                cols: "*",
                kind: "place",
                item: pl.clone(),
                template: "place_id = ref({h})".to_owned(),
                fallback_ref_in_text: Some(pl.title),
            },
            "read_events_at_place",
        );
    }

    for _ in 0..rc(125, 10) {
        let wi = pick_w(&mut rng);
        let (when_txt, when_ir) = *pick(REL_WHENS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "read_events_by_day", split, &mut rng),
            &[("when", when_txt)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "day, count(*)",
                "event",
                &format!("during('{when_ir}') GROUP BY day"),
            )),
            "read_events_by_day",
        );
    }

    for _ in 0..rc(95, 7) {
        let wi = pick_w(&mut rng);
        let text = pick_tmpl(bank, "read_events_cancelled", split, &mut rng).to_owned();
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::Fixed(select_where("*", "event", "status = 'cancelled'")),
            true,
            "read_events_cancelled",
        );
    }

    for _ in 0..rc(125, 10) {
        let wi = pick_w(&mut rng);
        let (when_txt, when_ir) = *pick(REL_WHENS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "read_events_count", split, &mut rng),
            &[("when", when_txt)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "count(*)",
                "event",
                &format!("during('{when_ir}')"),
            )),
            "read_events_count",
        );
    }

    for _ in 0..rc(95, 7) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let people: Vec<_> = w
            .spec
            .people
            .iter()
            .filter(|p| !p.trashed && !p.title.starts_with(&w.spec.twin_first))
            .collect();
        let p = people[rng.gen_range(people.len())];
        let Some(item) = w.entities.by_key.get(&p.key).cloned() else {
            continue;
        };
        let (when_txt, when_ir) = *pick(REL_WHENS, &mut rng);
        let p_surf = if is_train && rng.gen_range(2) == 0 {
            p.given.as_str()
        } else {
            p.title.as_str()
        };
        let text = fill(
            pick_tmpl(bank, "read_events_person_when", split, &mut rng),
            &[("p", p_surf), ("when", when_txt)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::SelectMatch {
                table: "event",
                cols: "*",
                kind: "person",
                item,
                template: format!("with_person = ref({{h}}) AND during('{when_ir}')"),
                fallback_ref_in_text: Some(p_surf.to_owned()),
            },
            "read_events_person_when",
        );
    }

    for _ in 0..rc(60, 6) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let tasks: Vec<_> = w
            .spec
            .tasks
            .iter()
            .filter(|t| !t.trashed && !t.done)
            .collect();
        let tk = tasks[rng.gen_range(tasks.len())];
        let Some(item) = w.entities.by_key.get(&tk.key).cloned() else {
            continue;
        };
        let surface = partial_ref(&tk.title, &mut rng, is_train);
        let text = fill(
            pick_tmpl(bank, "read_task_due_lookup", split, &mut rng),
            &[("t", &surface)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::SelectMatch {
                table: "task",
                cols: "due",
                kind: "task",
                item,
                template: "about({h})".to_owned(),
                fallback_ref_in_text: Some(surface.clone()),
            },
            "read_task_due_lookup",
        );
    }

    for _ in 0..rc(60, 6) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let people: Vec<_> = w
            .spec
            .people
            .iter()
            .filter(|p| !p.trashed && !p.title.starts_with(&w.spec.twin_first))
            .collect();
        let p = people[rng.gen_range(people.len())];
        let Some(item) = w.entities.by_key.get(&p.key).cloned() else {
            continue;
        };
        let p_surf = if is_train && rng.gen_range(2) == 0 {
            p.given.as_str()
        } else {
            p.title.as_str()
        };
        let text = fill(
            pick_tmpl(bank, "read_tasks_about_person", split, &mut rng),
            &[("p", p_surf)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::SelectMatch {
                table: "task",
                cols: "*",
                kind: "person",
                item,
                template: "about_person = ref({h})".to_owned(),
                fallback_ref_in_text: Some(p_surf.to_owned()),
            },
            "read_tasks_about_person",
        );
    }

    for _ in 0..rc(55, 6) {
        let wi = pick_w(&mut rng);
        let (wd_disp, wd_ir) = *pick(WEEKDAYS, &mut rng);
        let (when_txt, when_ir) = pick(
            &[
                ("today", "today".to_owned()),
                ("yesterday", "yesterday".to_owned()),
                (wd_disp, format!("last {wd_ir}")),
            ],
            &mut rng,
        )
        .clone();
        let text = fill(
            pick_tmpl(bank, "read_tasks_completed_on", split, &mut rng),
            &[("when", when_txt)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "*",
                "task",
                &format!("status = 'done' AND done_at = at('{when_ir}')"),
            )),
            "read_tasks_completed_on",
        );
    }

    for _ in 0..rc(70, 7) {
        let wi = pick_w(&mut rng);
        let (when_txt, when_ir) = *pick(REL_WHENS, &mut rng);
        let tmpl = pick_tmpl(bank, "read_tasks_count_open", split, &mut rng);
        let text = fill(tmpl, &[("when", when_txt)]);
        let filter = if tmpl.contains("{when}") {
            format!("status = 'open' AND during('{when_ir}')")
        } else {
            "status = 'open'".to_owned()
        };
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::Fixed(select_where("count(*)", "task", &filter)),
            !tmpl.contains("{when}"),
            "read_tasks_count_open",
        );
    }

    for _ in 0..rc(125, 10) {
        let wi = pick_w(&mut rng);
        let text = pick_tmpl(bank, "read_tasks_count_status", split, &mut rng).to_owned();
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::Fixed(format!(
                "{} GROUP BY status",
                select_cols("status, count(*)", "task")
            )),
            true,
            "read_tasks_count_status",
        );
    }

    for _ in 0..rc(65, 6) {
        let wi = pick_w(&mut rng);
        let text = pick_tmpl(bank, "read_tasks_ordered_due", split, &mut rng).to_owned();
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "*",
                "task",
                "status = 'open' ORDER BY due ASC",
            )),
            true,
            "read_tasks_ordered_due",
        );
    }

    for _ in 0..rc(55, 6) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let Some(parent_tk) = w.entities.subtask_parents.first().cloned() else {
            continue;
        };
        let surface = partial_ref(&parent_tk.title, &mut rng, is_train);
        let text = fill(
            pick_tmpl(bank, "read_tasks_subtasks", split, &mut rng),
            &[("t", &surface)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::SelectMatch {
                table: "task",
                cols: "*",
                kind: "task",
                item: parent_tk.clone(),
                template: "parent_id = ref({h})".to_owned(),
                fallback_ref_in_text: Some(surface.clone()),
            },
            "read_tasks_subtasks",
        );
    }

    for _ in 0..rc(55, 6) {
        let wi = pick_w(&mut rng);
        let text = pick_tmpl(bank, "read_tasks_undated", split, &mut rng).to_owned();
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::Fixed(select_where("*", "task", "status = 'open' AND due IS NULL")),
            true,
            "read_tasks_undated",
        );
    }

    for _ in 0..rc(110, 8) {
        let wi = pick_w(&mut rng);
        let (when_txt, when_ir) = *pick(span_whens, &mut rng);
        let text = fill(
            pick_tmpl(bank, "read_daily_exercise", split, &mut rng),
            &[("when", when_txt)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "sum(value)",
                "measurement",
                &format!("metric = 'exercise_min' AND during('{when_ir}')"),
            )),
            "read_daily_exercise",
        );
    }

    for _ in 0..rc(240, 15) {
        let wi = pick_w(&mut rng);
        let (m_word, m_key) = *pick(metric_words, &mut rng);
        let (when_txt, when_ir) = *pick(span_whens, &mut rng);
        let n_val = 3 + rng.gen_range(8);
        let tmpl = pick_tmpl(bank, "read_daily_latest_when", split, &mut rng);
        let text = fill(
            tmpl,
            &[
                ("metric_word", m_word),
                ("n", &n_val.to_string()),
                ("when", when_txt),
            ],
        );
        let lim = if tmpl.contains("{n}") { n_val } else { 1 };
        let filter = if tmpl.contains("{when}") {
            format!("metric = '{m_key}' AND during('{when_ir}') ORDER BY day DESC LIMIT {lim}")
        } else {
            format!("metric = '{m_key}' ORDER BY day DESC LIMIT {lim}")
        };
        let cols = if m_key == "weight_kg" && !tmpl.contains("{n}") && !tmpl.contains("{when}") {
            "value"
        } else {
            "*"
        };
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(select_where(cols, "measurement", &filter)),
            "read_daily_latest_when",
        );
    }

    for _ in 0..rc(105, 8) {
        let wi = pick_w(&mut rng);
        let (when_txt, when_ir) = *pick(span_whens, &mut rng);
        let tmpl = pick_tmpl(bank, "read_daily_resting_hr", split, &mut rng);
        let text = fill(tmpl, &[("when", when_txt)]);
        let filter = if tmpl.contains("{when}") {
            format!("metric = 'resting_hr_bpm' AND during('{when_ir}')")
        } else {
            "metric = 'resting_hr_bpm' AND during('this month')".to_owned()
        };
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(select_where("avg(value)", "measurement", &filter)),
            !tmpl.contains("{when}"),
            "read_daily_resting_hr",
        );
    }

    for _ in 0..rc(120, 9) {
        let wi = pick_w(&mut rng);
        let (m_word, m_key) = *pick(metric_words, &mut rng);
        let (when_txt, when_ir) = *pick(span_whens, &mut rng);
        let text = fill(
            pick_tmpl(bank, "read_daily_series", split, &mut rng),
            &[("metric_word", m_word), ("when", when_txt)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "day, value",
                "measurement",
                &format!("metric = '{m_key}' AND during('{when_ir}')"),
            )),
            "read_daily_series",
        );
    }

    for (fam, dir) in [
        ("read_daily_extremum_high", "DESC"),
        ("read_daily_extremum_low", "ASC"),
    ] {
        for _ in 0..rc(155, 12) {
            let wi = pick_w(&mut rng);
            let (m_word, m_key) = *pick(metric_words, &mut rng);
            let (when_txt, when_ir) = *pick(span_whens, &mut rng);
            let tmpl = pick_tmpl(bank, fam, split, &mut rng);
            let text = fill(tmpl, &[("metric_word", m_word), ("when", when_txt)]);
            let filter = if tmpl.contains("{when}") {
                format!("metric = '{m_key}' AND during('{when_ir}') ORDER BY value {dir} LIMIT 1")
            } else {
                format!("metric = '{m_key}' ORDER BY value {dir} LIMIT 1")
            };
            push_s(
                &mut candidates,
                &mut rng,
                Slice::S3,
                wi,
                text,
                TargetSpec::Fixed(select_where("*", "measurement", &filter)),
                fam,
            );
        }
    }

    for _ in 0..rc(60, 6) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let alb = w.entities.album_ids[rng.gen_range(w.entities.album_ids.len())].clone();
        let text = fill(
            pick_tmpl(bank, "read_photos_count_album", split, &mut rng),
            &[("album", &alb.title)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::SelectMatch {
                table: "photo",
                cols: "count(*)",
                kind: "album",
                item: alb.clone(),
                template: "album_id = ref({h})".to_owned(),
                fallback_ref_in_text: Some(alb.title),
            },
            "read_photos_count_album",
        );
    }

    for _ in 0..rc(65, 6) {
        let wi = pick_w(&mut rng);
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let (when_txt, when_ir) = *pick(
            &[
                ("this month", "this month"),
                ("last month", "last month"),
                ("this week", "this week"),
                (m_disp, m_canon),
            ],
            &mut rng,
        );
        let tmpl = pick_tmpl(bank, "read_photos_count_all", split, &mut rng);
        let text = fill(tmpl, &[("when", when_txt)]);
        let stmt = if tmpl.contains("{when}") {
            select_where("count(*)", "photo", &format!("during('{when_ir}')"))
        } else {
            select_cols("count(*)", "photo")
        };
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::Fixed(stmt),
            !tmpl.contains("{when}"),
            "read_photos_count_all",
        );
    }

    for p_idx in 0..rc(185, 13) {
        let wi = pick_w(&mut rng);
        let n_val = 2 + rng.gen_range(9);
        let tmpl = if p_idx % 5 < 3 {
            bank.pick_matching("read_photos_latest", split, &mut rng, |t| {
                !t.contains("{n}")
            })
            .unwrap_or_else(|| pick_tmpl(bank, "read_photos_latest", split, &mut rng))
        } else {
            bank.pick_matching("read_photos_latest", split, &mut rng, |t| t.contains("{n}"))
                .unwrap_or_else(|| pick_tmpl(bank, "read_photos_latest", split, &mut rng))
        };
        let text = fill(tmpl, &[("n", &n_val.to_string())]);
        let lim = if tmpl.contains("{n}") { n_val } else { 1 };
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::Fixed(format!(
                "{} ORDER BY taken_at DESC LIMIT {lim}",
                select_cols("*", "photo")
            )),
            !tmpl.contains("{n}"),
            "read_photos_latest",
        );
    }

    for _ in 0..rc(80, 7) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let people: Vec<_> = w
            .spec
            .people
            .iter()
            .filter(|p| !p.trashed && !p.title.starts_with(&w.spec.twin_first))
            .collect();
        let p = people[rng.gen_range(people.len())];
        let Some(item) = w.entities.by_key.get(&p.key).cloned() else {
            continue;
        };
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let (when_txt, when_ir) = *pick(
            &[
                ("this month", "this month"),
                ("last month", "last month"),
                (m_disp, m_canon),
            ],
            &mut rng,
        );
        let p_surf = if is_train && rng.gen_range(2) == 0 {
            p.given.as_str()
        } else {
            p.title.as_str()
        };
        let text = fill(
            pick_tmpl(bank, "read_photos_person_when", split, &mut rng),
            &[("p", p_surf), ("when", when_txt)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::SelectMatch {
                table: "photo",
                cols: "*",
                kind: "person",
                item,
                template: format!("with_person = ref({{h}}) AND during('{when_ir}')"),
                fallback_ref_in_text: Some(p_surf.to_owned()),
            },
            "read_photos_person_when",
        );
    }

    for _ in 0..rc(55, 6) {
        let wi = pick_w(&mut rng);
        let text = pick_tmpl(bank, "read_photos_starred", split, &mut rng).to_owned();
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::Fixed(select_where("*", "photo", "starred = true")),
            true,
            "read_photos_starred",
        );
    }

    for _ in 0..rc(60, 6) {
        let wi = pick_w(&mut rng);
        let text = pick_tmpl(bank, "read_photos_unfiled", split, &mut rng).to_owned();
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::Fixed(select_where("*", "photo", "album_id IS NULL")),
            true,
            "read_photos_unfiled",
        );
    }

    for _ in 0..rc(185, 13) {
        let wi = pick_w(&mut rng);
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let day_n = 1 + rng.gen_range(27);
        let (md_disp, md_ir) = month_day_surface(m_disp, m_canon, day_n, &mut rng);
        let ord_disp = format!("the {}", ordinal_day(day_n));
        let ord_ir = format!("day {day_n}");
        let (when_txt, when_ir) = *pick(
            &[
                ("this week", "this week"),
                ("last week", "last week"),
                ("this month", "this month"),
                ("last month", "last month"),
                ("this year", "this year"),
                ("last year", "last year"),
                ("past 7 days", "past 7 days"),
                ("past 30 days", "past 30 days"),
                ("day before yesterday", "day before yesterday"),
                ("yesterday morning", "yesterday morning"),
                (m_disp, m_canon),
                (md_disp.as_str(), md_ir.as_str()),
                (ord_disp.as_str(), ord_ir.as_str()),
            ],
            &mut rng,
        );
        let text = fill(
            pick_tmpl(bank, "read_photos_when", split, &mut rng),
            &[("when", when_txt)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Fixed(select_where("*", "photo", &format!("during('{when_ir}')"))),
            "read_photos_when",
        );
    }

    for _ in 0..rc(75, 7) {
        let wi = pick_w(&mut rng);
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let day_n = 1 + rng.gen_range(27);
        let (md_disp, md_ir) = month_day_surface(m_disp, m_canon, day_n, &mut rng);
        let (when_txt, when_ir) = *pick(
            &[
                ("this week", "this week"),
                ("this month", "this month"),
                ("last month", "last month"),
                ("this year", "this year"),
                ("last year", "last year"),
                ("past 7 days", "past 7 days"),
                ("past 30 days", "past 30 days"),
                ("day before yesterday", "day before yesterday"),
                (m_disp, m_canon),
                (md_disp.as_str(), md_ir.as_str()),
            ],
            &mut rng,
        );
        let tmpl = pick_tmpl(bank, "read_workouts_count", split, &mut rng);
        let text = fill(tmpl, &[("when", when_txt)]);
        let stmt = if tmpl.contains("{when}") {
            select_where("count(*)", "workout", &format!("during('{when_ir}')"))
        } else {
            select_cols("count(*)", "workout")
        };
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(stmt),
            !tmpl.contains("{when}"),
            "read_workouts_count",
        );
    }

    for _ in 0..rc(85, 8) {
        let wi = pick_w(&mut rng);
        let wkind = *pick(wkinds, &mut rng);
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let day_n = 1 + rng.gen_range(27);
        let (md_disp, md_ir) = month_day_surface(m_disp, m_canon, day_n, &mut rng);
        let (when_txt, when_ir) = *pick(
            &[
                ("this week", "this week"),
                ("this month", "this month"),
                ("last month", "last month"),
                ("this year", "this year"),
                ("last year", "last year"),
                ("past 7 days", "past 7 days"),
                ("past 30 days", "past 30 days"),
                ("day before yesterday", "day before yesterday"),
                (m_disp, m_canon),
                (md_disp.as_str(), md_ir.as_str()),
            ],
            &mut rng,
        );
        let text = fill(
            pick_tmpl(bank, "read_workouts_kind_dist", split, &mut rng),
            &[("wkind", wkind), ("when", when_txt)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "sum(distance_m)",
                "workout",
                &format!("kind = {} AND during('{when_ir}')", sq(wkind)),
            )),
            "read_workouts_kind_dist",
        );
    }

    for _ in 0..rc(85, 8) {
        let wi = pick_w(&mut rng);
        let wkind = *pick(wkinds, &mut rng);
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let day_n = 1 + rng.gen_range(27);
        let (md_disp, md_ir) = month_day_surface(m_disp, m_canon, day_n, &mut rng);
        let (when_txt, when_ir) = *pick(
            &[
                ("this week", "this week"),
                ("this month", "this month"),
                ("last month", "last month"),
                ("this year", "this year"),
                ("last year", "last year"),
                ("past 7 days", "past 7 days"),
                ("past 30 days", "past 30 days"),
                ("day before yesterday", "day before yesterday"),
                (m_disp, m_canon),
                (md_disp.as_str(), md_ir.as_str()),
            ],
            &mut rng,
        );
        let tmpl = pick_tmpl(bank, "read_workouts_kind_list", split, &mut rng);
        let text = fill(tmpl, &[("wkind", wkind), ("when", when_txt)]);
        let filter = if tmpl.contains("{when}") {
            format!("kind = {} AND during('{when_ir}')", sq(wkind))
        } else {
            format!("kind = {}", sq(wkind))
        };
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(select_where("*", "workout", &filter)),
            "read_workouts_kind_list",
        );
    }

    for _ in 0..rc(80, 7) {
        let wi = pick_w(&mut rng);
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let day_n = 1 + rng.gen_range(27);
        let (md_disp, md_ir) = month_day_surface(m_disp, m_canon, day_n, &mut rng);
        let (when_txt, when_ir) = *pick(
            &[
                ("this week", "this week"),
                ("last week", "last week"),
                ("this month", "this month"),
                ("last month", "last month"),
                ("this year", "this year"),
                ("last year", "last year"),
                ("past 7 days", "past 7 days"),
                ("past 30 days", "past 30 days"),
                ("day before yesterday", "day before yesterday"),
                (m_disp, m_canon),
                (md_disp.as_str(), md_ir.as_str()),
            ],
            &mut rng,
        );
        let text = fill(
            pick_tmpl(bank, "read_workouts_moving", split, &mut rng),
            &[("when", when_txt)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "sum(moving_s)",
                "workout",
                &format!("during('{when_ir}')"),
            )),
            "read_workouts_moving",
        );
    }

    for _ in 0..rc(105, 8) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let acct = w.entities.account_ids[rng.gen_range(w.entities.account_ids.len())].clone();
        let text = fill(
            pick_tmpl(bank, "read_account_balance", split, &mut rng),
            &[("acct", &acct.title)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::SelectMatch {
                table: "account",
                cols: "balance",
                kind: "account",
                item: acct.clone(),
                template: "about({h})".to_owned(),
                fallback_ref_in_text: Some(acct.title),
            },
            "read_account_balance",
        );
    }

    for _ in 0..rc(130, 10) {
        let wi = pick_w(&mut rng);
        let (t_disp, t_code) = *pick(acct_types, &mut rng);
        let text = fill(
            pick_tmpl(bank, "read_accounts_sum_type", split, &mut rng),
            &[("acct_type", t_disp)],
        );
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "sum(balance)",
                "account",
                &format!("type = '{t_code}'"),
            )),
            true,
            "read_accounts_sum_type",
        );
    }

    for _ in 0..rc(95, 7) {
        let wi = pick_w(&mut rng);
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "read_budgets_all_month", split, &mut rng),
            &[("month", m_disp)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(select_where("*", "budget", &format!("during('{m_canon}')"))),
            "read_budgets_all_month",
        );
    }

    for _ in 0..rc(125, 8) {
        let wi = pick_w(&mut rng);
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "read_budgets_over_all", split, &mut rng),
            &[("month", m_disp)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "*",
                "budget",
                &format!("remaining < 0 AND during('{m_canon}')"),
            )),
            "read_budgets_over_all",
        );
    }

    for _ in 0..rc(60, 6) {
        let wi = pick_w(&mut rng);
        let (cat_txt, cat_ir) = *pick(CATS, &mut rng);
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "read_txn_avg_cat", split, &mut rng),
            &[("cat", cat_txt), ("month", m_disp)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "avg(amount)",
                "txn",
                &format!(
                    "flow = 'out' AND about({}) AND during('{m_canon}')",
                    sq(cat_ir)
                ),
            )),
            "read_txn_avg_cat",
        );
    }

    for _ in 0..rc(60, 6) {
        let wi = pick_w(&mut rng);
        let (cat_txt, cat_ir) = *pick(CATS, &mut rng);
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "read_txn_excl_cat", split, &mut rng),
            &[("cat", cat_txt), ("month", m_disp)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "*",
                "txn",
                &format!(
                    "flow = 'out' AND NOT about({}) AND during('{m_canon}') ORDER BY amount DESC LIMIT 1",
                    sq(cat_ir)
                ),
            )),
            "read_txn_excl_cat",
        );
    }

    for _ in 0..rc(245, 16) {
        let wi = pick_w(&mut rng);
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "read_txn_group_category", split, &mut rng),
            &[("month", m_disp)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "category_id, sum(amount)",
                "txn",
                &format!("flow = 'out' AND during('{m_canon}') GROUP BY category_id"),
            )),
            "read_txn_group_category",
        );
    }

    for _ in 0..rc(175, 14) {
        let wi = pick_w(&mut rng);
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let day_n = 1 + rng.gen_range(27);
        let (md_disp, md_ir) = month_day_surface(m_disp, m_canon, day_n, &mut rng);
        let ord_disp = format!("the {}", ordinal_day(day_n));
        let ord_ir = format!("day {day_n}");
        let (when_txt, when_ir) = *pick(
            &[
                ("today", "today"),
                ("yesterday", "yesterday"),
                ("this week", "this week"),
                ("last week", "last week"),
                ("this month", "this month"),
                ("last month", "last month"),
                ("this year", "this year"),
                ("last year", "last year"),
                ("past 7 days", "past 7 days"),
                ("past 30 days", "past 30 days"),
                ("day before yesterday", "day before yesterday"),
                ("yesterday evening", "yesterday evening"),
                (m_disp, m_canon),
                (md_disp.as_str(), md_ir.as_str()),
                (ord_disp.as_str(), ord_ir.as_str()),
            ],
            &mut rng,
        );
        let text = fill(
            pick_tmpl(bank, "read_txn_list_when", split, &mut rng),
            &[("when", when_txt)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Fixed(select_where("*", "txn", &format!("during('{when_ir}')"))),
            "read_txn_list_when",
        );
    }

    for t_idx in 0..rc(85, 8) {
        let wi = pick_w(&mut rng);
        let n_val = 2 + rng.gen_range(6);
        let tmpl = if t_idx % 2 == 0 {
            bank.pick_matching("read_txn_latest", split, &mut rng, |t| !t.contains("{n}"))
                .unwrap_or_else(|| pick_tmpl(bank, "read_txn_latest", split, &mut rng))
        } else {
            bank.pick_matching("read_txn_latest", split, &mut rng, |t| t.contains("{n}"))
                .unwrap_or_else(|| pick_tmpl(bank, "read_txn_latest", split, &mut rng))
        };
        let text = fill(tmpl, &[("n", &n_val.to_string())]);
        let lim = if tmpl.contains("{n}") { n_val } else { 1 };
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::Fixed(format!(
                "{} ORDER BY posted_on DESC LIMIT {lim}",
                select_cols("*", "txn")
            )),
            true,
            "read_txn_latest",
        );
    }

    for (fam, table, cnt_tr, cnt_ev) in [
        ("read_unfiltered_people", "person", 80, 7),
        ("read_unfiltered_events", "event", 60, 6),
        ("read_unfiltered_txns", "txn", 55, 5),
        ("read_unfiltered_budgets", "budget", 60, 6),
        ("read_unfiltered_documents", "document", 55, 5),
        ("read_unfiltered_daily_figures", "measurement", 45, 5),
    ] {
        for _ in 0..rc(cnt_tr, cnt_ev) {
            let wi = pick_w(&mut rng);
            let tmpl = pick_tmpl(bank, fam, split, &mut rng);
            let cols = if is_count_tmpl(tmpl) { "count(*)" } else { "*" };
            push_rep(
                &mut candidates,
                &mut rng,
                Slice::S1,
                wi,
                tmpl.to_owned(),
                TargetSpec::Fixed(select_cols(cols, table)),
                true,
                fam,
            );
        }
    }

    for _ in 0..rc(60, 6) {
        let wi = pick_w(&mut rng);
        let i1 = rng.gen_range(CATS.len());
        let i2 = (i1 + 1 + rng.gen_range(CATS.len() - 1)) % CATS.len();
        let (c1_t, c1_ir) = CATS[i1];
        let (c2_t, c2_ir) = CATS[i2];
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "read_txn_or_cats_group", split, &mut rng),
            &[("cat1", c1_t), ("cat2", c2_t), ("month", m_disp)],
        );
        let filter = format!(
            "flow = 'out' AND (about({}) OR about({})) AND during('{m_canon}') GROUP BY category_id",
            sq(c1_ir),
            sq(c2_ir)
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(select_where("category_id, sum(amount)", "txn", &filter)),
            "read_txn_or_cats_group",
        );
    }

    for _ in 0..rc(55, 6) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let shop = *pick(
            &[
                w.spec.cafe_name.as_str(),
                w.spec.grocery_shop.as_str(),
                w.spec.freq_shop.as_str(),
                w.spec.fuel_shop.as_str(),
                w.spec.utility_shop.as_str(),
                w.spec.pharmacy_shop.as_str(),
            ],
            &mut rng,
        );
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "read_txn_shop_count", split, &mut rng),
            &[("shop", shop), ("month", m_disp)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "count(*)",
                "txn",
                &format!("about({}) AND during('{m_canon}')", sq(shop)),
            )),
            "read_txn_shop_count",
        );
    }

    for _ in 0..rc(55, 6) {
        let wi = pick_w(&mut rng);
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "read_txn_uncat_month", split, &mut rng),
            &[("month", m_disp)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "*",
                "txn",
                &format!("category_id IS NULL AND during('{m_canon}')"),
            )),
            "read_txn_uncat_month",
        );
    }

    for _ in 0..rc(85, 7) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let (title, body) = *pick(new_notes, &mut rng);
        let folder = w.entities.folder_ids[rng.gen_range(w.entities.folder_ids.len())].clone();
        let text = fill(
            pick_tmpl(bank, "doc_create_in_folder", split, &mut rng),
            &[("title", title), ("body", body), ("folder", &folder.title)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "document.add",
                args: vec![
                    ArgSpec::Raw("title", sq(title)),
                    ArgSpec::Raw("body_text", sq(body)),
                    ArgSpec::ListRef {
                        field: "parent_id",
                        kind: "folder",
                        item: folder.clone(),
                        fallback_name: folder.title,
                    },
                ],
            },
            "doc_create_in_folder",
        );
    }

    for _ in 0..rc(190, 14) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let events: Vec<_> = w
            .spec
            .events
            .iter()
            .filter(|e| !e.trashed && !e.cancelled)
            .collect();
        let ev = events[rng.gen_range(events.len())];
        let Some(item) = w.entities.by_key.get(&ev.key).cloned() else {
            continue;
        };
        let new_title = *pick(new_events, &mut rng);
        let surface = partial_ref(&ev.title, &mut rng, is_train);
        let text = fill(
            pick_tmpl(bank, "event_edit_rename", split, &mut rng),
            &[("ev", &surface), ("new_title", new_title)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "event.edit",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "event",
                        item,
                        fallback_name: Some(surface.clone()),
                    },
                    ArgSpec::Raw("title", sq(new_title)),
                ],
            },
            "event_edit_rename",
        );
    }

    for _ in 0..rc(130, 10) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let tasks: Vec<_> = w
            .spec
            .tasks
            .iter()
            .filter(|t| !t.trashed && !t.done)
            .collect();
        let tk = tasks[rng.gen_range(tasks.len())];
        let Some(item) = w.entities.by_key.get(&tk.key).cloned() else {
            continue;
        };
        let new_title = *pick(new_tasks, &mut rng);
        let surface = partial_ref(&tk.title, &mut rng, is_train);
        let text = fill(
            pick_tmpl(bank, "task_edit_rename", split, &mut rng),
            &[("t", &surface), ("new_title", new_title)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "task.edit",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "task",
                        item,
                        fallback_name: Some(surface.clone()),
                    },
                    ArgSpec::Raw("title", sq(new_title)),
                ],
            },
            "task_edit_rename",
        );
    }

    for _ in 0..rc(280, 16) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let (fkind, table, ftitle) = match rng.gen_range(4) {
            0 => {
                let people: Vec<_> = w
                    .spec
                    .people
                    .iter()
                    .filter(|p| !p.trashed && !p.title.starts_with(&w.spec.twin_first))
                    .collect();
                (
                    "person",
                    "person",
                    people[rng.gen_range(people.len())].title.to_owned(),
                )
            }
            1 => {
                let tasks: Vec<_> = w.spec.tasks.iter().filter(|t| !t.trashed).collect();
                (
                    "task",
                    "task",
                    tasks[rng.gen_range(tasks.len())].title.to_owned(),
                )
            }
            2 => {
                let notes: Vec<_> = w.spec.notes.iter().filter(|n| !n.trashed).collect();
                (
                    "note",
                    "note",
                    notes[rng.gen_range(notes.len())].title.to_owned(),
                )
            }
            _ => {
                let events: Vec<_> = w.spec.events.iter().filter(|e| !e.trashed).collect();
                (
                    "event",
                    "event",
                    events[rng.gen_range(events.len())].title.to_owned(),
                )
            }
        };
        let text = pick_tmpl(bank, "read_focus_ref_it", split, &mut rng).to_owned();
        candidates.push(Candidate {
            slice: Slice::S7,
            world_idx: wi,
            anchor: random_anchor(&mut rng),
            hour: 10,
            minute: 0,
            user_text: text,
            prev_ask: None,
            prev_stmt: None,
            prev_results: Vec::new(),
            prev_val: None,
            focus: Some((fkind.to_owned(), ftitle)),
            pending: None,
            pending_proposal: None,
            undo: None,
            extra_actions: Vec::new(),
            ocr_lines: Vec::new(),
            image_card: None,
            target_builder: TargetSpec::Fixed(select_where("*", table, "ref(it)")),
            allow_repeat_text: true,
            allow_typo: true,
            pair: None,
            tag: "followup_focus_read",
        });
    }

    for _ in 0..rc(75, 7) {
        let wi = pick_w(&mut rng);
        let (wd_disp, wd_ir) = *pick(WEEKDAYS, &mut rng);
        let (when_txt, when_ir) = pick(
            &[
                ("today", "today".to_owned()),
                ("yesterday", "yesterday".to_owned()),
                (wd_disp, format!("last {wd_ir}")),
            ],
            &mut rng,
        )
        .clone();
        let text = fill(
            pick_tmpl(bank, "read_journal_day", split, &mut rng),
            &[("when", when_txt)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "*",
                "note",
                &format!("journal_on = at('{when_ir}')"),
            )),
            "read_journal_day",
        );
    }

    for _ in 0..rc(65, 6) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let people: Vec<_> = w
            .spec
            .people
            .iter()
            .filter(|p| !p.trashed && !p.title.starts_with(&w.spec.twin_first))
            .collect();
        let p = people[rng.gen_range(people.len())];
        let Some(item) = w.entities.by_key.get(&p.key).cloned() else {
            continue;
        };
        let p_surf = if is_train && rng.gen_range(2) == 0 {
            p.given.as_str()
        } else {
            p.title.as_str()
        };
        let text = fill(
            pick_tmpl(bank, "read_notes_about_person", split, &mut rng),
            &[("p", p_surf)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::SelectMatch {
                table: "note",
                cols: "*",
                kind: "person",
                item,
                template: "about_person = ref({h})".to_owned(),
                fallback_ref_in_text: Some(p_surf.to_owned()),
            },
            "read_notes_about_person",
        );
    }

    for _ in 0..rc(60, 6) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let nb = w.entities.notebook_ids[rng.gen_range(w.entities.notebook_ids.len())].clone();
        let text = fill(
            pick_tmpl(bank, "read_notes_count_nb", split, &mut rng),
            &[("nb", &nb.title)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::SelectMatch {
                table: "note",
                cols: "count(*)",
                kind: "notebook",
                item: nb.clone(),
                template: "parent_id = ref({h})".to_owned(),
                fallback_ref_in_text: Some(nb.title),
            },
            "read_notes_count_nb",
        );
    }

    for _ in 0..rc(55, 6) {
        let wi = pick_w(&mut rng);
        let text = pick_tmpl(bank, "read_notes_latest", split, &mut rng).to_owned();
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::Fixed(format!(
                "{} ORDER BY created_at DESC LIMIT 1",
                select_cols("*", "note")
            )),
            true,
            "read_notes_latest",
        );
    }

    for b_idx in 0..rc(70, 7) {
        let wi = pick_w(&mut rng);
        let text = pick_tmpl(bank, "read_people_upcoming_bdays", split, &mut rng).to_owned();
        let lim = if b_idx % 2 == 0 { 3 } else { 5 };
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "*",
                "person",
                &format!("birthday IS NOT NULL ORDER BY birthday ASC LIMIT {lim}"),
            )),
            true,
            "read_people_upcoming_bdays",
        );
    }

    for (fam, col) in [
        ("read_person_birthday", "birthday"),
        ("read_person_org_of", "org"),
        ("read_person_phone", "phone"),
    ] {
        for _ in 0..rc(77, 7) {
            let wi = pick_w(&mut rng);
            let w = &worlds[wi];
            let people: Vec<_> = w
                .spec
                .people
                .iter()
                .filter(|p| !p.trashed && !p.title.starts_with(&w.spec.twin_first))
                .collect();
            let p = people[rng.gen_range(people.len())];
            let Some(item) = w.entities.by_key.get(&p.key).cloned() else {
                continue;
            };
            let p_surf = if is_train && rng.gen_range(2) == 0 {
                p.given.as_str()
            } else {
                p.title.as_str()
            };
            let text = fill(pick_tmpl(bank, fam, split, &mut rng), &[("p", p_surf)]);
            push_s(
                &mut candidates,
                &mut rng,
                Slice::S1,
                wi,
                text,
                TargetSpec::SelectMatch {
                    table: "person",
                    cols: col,
                    kind: "person",
                    item,
                    template: "about({h})".to_owned(),
                    fallback_ref_in_text: Some(p_surf.to_owned()),
                },
                fam,
            );
        }
    }

    for _ in 0..rc(100, 9) {
        let wi = pick_w(&mut rng);
        let pct = 5 + rng.gen_range(35);
        let amt_n = (2 + rng.gen_range(40)) * 50;
        let text = fill(
            pick_tmpl(bank, "eval_percent_of", split, &mut rng),
            &[("num", &pct.to_string()), ("amt_num", &amt_n.to_string())],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S6,
            wi,
            text,
            TargetSpec::Fixed(format!("EVAL {pct}% * {amt_n}")),
            "eval_pct",
        );
    }

    for _ in 0..rc(100, 9) {
        let wi = pick_w(&mut rng);
        let pct = 5 + rng.gen_range(45);
        let amt_n = (2 + rng.gen_range(40)) * 50;
        let text = fill(
            pick_tmpl(bank, "eval_discount_off", split, &mut rng),
            &[("num", &pct.to_string()), ("amt_num", &amt_n.to_string())],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S6,
            wi,
            text,
            TargetSpec::Fixed(format!("EVAL {amt_n} - ({pct}% * {amt_n})")),
            "eval_discount",
        );
    }

    for _ in 0..rc(95, 9) {
        let wi = pick_w(&mut rng);
        let ways = 2 + rng.gen_range(7);
        let total = (5 + rng.gen_range(40)) * 100;
        let text = fill(
            pick_tmpl(bank, "eval_split_bill", split, &mut rng),
            &[("amt_num", &total.to_string()), ("num", &ways.to_string())],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S6,
            wi,
            text,
            TargetSpec::Fixed(format!("EVAL {total} / {ways}")),
            "eval_split",
        );
    }

    for _ in 0..rc(130, 12) {
        let wi = pick_w(&mut rng);
        let (src_u, dst_u, lo, hi) = *pick(UNIT_PAIRS, &mut rng);
        let num = lo + rng.gen_range(hi - lo + 1);
        let text = fill(
            pick_tmpl(bank, "eval_unit_convert", split, &mut rng),
            &[
                ("num", &num.to_string()),
                ("src_u", src_u),
                ("dst_u", dst_u),
            ],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S6,
            wi,
            text,
            TargetSpec::Fixed(format!("EVAL {num} {src_u} in {dst_u}")),
            "eval_unit_convert",
        );
    }

    for (fam, is_sub) in [("eval_weekday", false), ("eval_days_until", true)] {
        for _ in 0..rc(85, 8) {
            let wi = pick_w(&mut rng);
            let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
            let day = 1 + rng.gen_range(27);
            let (d_disp, d_ir) = date_in_year(m_disp, m_canon, day);
            let tmpl = pick_tmpl(bank, fam, split, &mut rng);
            let text = fill(tmpl, &[("date_str", &d_disp)]);
            let lit = if tmpl.contains("christmas") {
                "christmas".to_owned()
            } else if tmpl.contains("new year") {
                "new year".to_owned()
            } else {
                d_ir
            };
            let expr = if is_sub {
                format!("EVAL date('{lit}') - today()")
            } else {
                format!("EVAL weekday(date('{lit}'))")
            };
            push_s(
                &mut candidates,
                &mut rng,
                Slice::S6,
                wi,
                text,
                TargetSpec::Fixed(expr),
                fam,
            );
        }
    }

    for _ in 0..rc(95, 10) {
        let wi = pick_w(&mut rng);
        let (cat_txt, cat_ir) = *pick(CATS, &mut rng);
        let i1 = rng.gen_range(MONTHS.len());
        let i2 = (i1 + 1 + rng.gen_range(MONTHS.len() - 1)) % MONTHS.len();
        let (m1_d, m1_c) = MONTHS[i1];
        let (m2_d, m2_c) = MONTHS[i2];
        let tmpl = pick_tmpl(bank, "eval_spend_delta_months", split, &mut rng);
        let text = fill(tmpl, &[("cat", cat_txt), ("m1", m1_d), ("m2", m2_d)]);
        let (q1, q2) = if tmpl.contains("{cat}") {
            (
                select_where(
                    "sum(amount)",
                    "txn",
                    &format!(
                        "flow = 'out' AND about({}) AND during('{m1_c}')",
                        sq(cat_ir)
                    ),
                ),
                select_where(
                    "sum(amount)",
                    "txn",
                    &format!(
                        "flow = 'out' AND about({}) AND during('{m2_c}')",
                        sq(cat_ir)
                    ),
                ),
            )
        } else {
            (
                select_where(
                    "sum(amount)",
                    "txn",
                    &format!("flow = 'out' AND during('{m1_c}')"),
                ),
                select_where(
                    "sum(amount)",
                    "txn",
                    &format!("flow = 'out' AND during('{m2_c}')"),
                ),
            )
        };
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S6,
            wi,
            text,
            TargetSpec::Fixed(format!("$1 = {q1}; $2 = {q2}; EVAL $1 - $2")),
            "eval_select_spend_delta",
        );
    }

    for _ in 0..rc(85, 10) {
        let wi = pick_w(&mut rng);
        let (cat_txt, cat_ir) = *pick(CATS, &mut rng);
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let tmpl = pick_tmpl(bank, "eval_spend_pct_income", split, &mut rng);
        let text = fill(tmpl, &[("cat", cat_txt), ("month", m_disp)]);
        let q1 = select_where(
            "sum(amount)",
            "txn",
            &format!(
                "flow = 'out' AND about({}) AND during('{m_canon}')",
                sq(cat_ir)
            ),
        );
        let q2 = select_where(
            "sum(amount)",
            "txn",
            &format!("flow = 'in' AND during('{m_canon}')"),
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S6,
            wi,
            text,
            TargetSpec::Fixed(format!("$1 = {q1}; $2 = {q2}; EVAL $1 / $2 in %")),
            "eval_select_spend_pct",
        );
    }

    for _ in 0..rc(85, 10) {
        let wi = pick_w(&mut rng);
        let i1 = rng.gen_range(MONTHS.len());
        let i2 = (i1 + 1 + rng.gen_range(MONTHS.len() - 1)) % MONTHS.len();
        let (m1_d, m1_c) = MONTHS[i1];
        let (m2_d, m2_c) = MONTHS[i2];
        let text = fill(
            pick_tmpl(bank, "eval_workout_delta_months", split, &mut rng),
            &[("m1", m1_d), ("m2", m2_d)],
        );
        let q1 = select_where("sum(distance_m)", "workout", &format!("during('{m1_c}')"));
        let q2 = select_where("sum(distance_m)", "workout", &format!("during('{m2_c}')"));
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S6,
            wi,
            text,
            TargetSpec::Fixed(format!("$1 = {q1}; $2 = {q2}; EVAL $1 - $2")),
            "eval_select_workout_delta",
        );
    }

    for _ in 0..rc(135, 12) {
        let wi = pick_w(&mut rng);
        let pct = 5 + rng.gen_range(26);
        let amt_n = (2 + rng.gen_range(40)) * 25;
        let text = fill(
            pick_tmpl(bank, "eval_tip_markup", split, &mut rng),
            &[("num", &pct.to_string()), ("amt_num", &amt_n.to_string())],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S6,
            wi,
            text,
            TargetSpec::Fixed(format!("EVAL {amt_n} + {pct}% * {amt_n}")),
            "eval_tip_markup",
        );
    }

    for _ in 0..rc(95, 10) {
        let wi = pick_w(&mut rng);
        let a = 12 + rng.gen_range(980);
        let b = 11 + rng.gen_range(850);
        let text = fill(
            pick_tmpl(bank, "eval_add_numbers", split, &mut rng),
            &[("a", &a.to_string()), ("b", &b.to_string())],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S6,
            wi,
            text,
            TargetSpec::Fixed(format!("EVAL {a} + {b}")),
            "eval_add_numbers",
        );
    }

    for _ in 0..rc(95, 10) {
        let wi = pick_w(&mut rng);
        let a = 3 + rng.gen_range(45);
        let b = 4 + rng.gen_range(95);
        let text = fill(
            pick_tmpl(bank, "eval_multiply_numbers", split, &mut rng),
            &[("a", &a.to_string()), ("b", &b.to_string())],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S6,
            wi,
            text,
            TargetSpec::Fixed(format!("EVAL {a} * {b}")),
            "eval_multiply_numbers",
        );
    }

    for _ in 0..rc(105, 10) {
        let wi = pick_w(&mut rng);
        let text = pick_tmpl(bank, "eval_today_date", split, &mut rng).to_owned();
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S6,
            wi,
            text,
            TargetSpec::Fixed("EVAL today()".to_owned()),
            true,
            "eval_today_date",
        );
    }

    for _ in 0..rc(135, 12) {
        let wi = pick_w(&mut rng);
        let unit = *pick(&["days", "weeks"], &mut rng);
        let num = if unit == "weeks" {
            2 + rng.gen_range(11)
        } else {
            2 + rng.gen_range(59)
        };
        let (base_disp, base_ir_opt) = match rng.gen_range(4) {
            0 | 1 => ("today".to_owned(), None),
            2 => {
                let (h_disp, h_ir) = *pick(
                    &[("christmas", "christmas"), ("new year", "new year")],
                    &mut rng,
                );
                (h_disp.to_owned(), Some(h_ir.to_owned()))
            }
            _ => {
                let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
                let day = 1 + rng.gen_range(27);
                let (d_disp, d_ir) = date_in_year(m_disp, m_canon, day);
                (d_disp, Some(d_ir))
            }
        };
        let text = fill(
            pick_tmpl(bank, "eval_date_offset", split, &mut rng),
            &[
                ("num", &num.to_string()),
                ("unit", unit),
                ("base_date", base_disp.as_str()),
            ],
        );
        let expr = match base_ir_opt {
            None => format!("EVAL today() + {num} {unit}"),
            Some(base_ir) => format!("EVAL date('{base_ir}') + {num} {unit}"),
        };
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S6,
            wi,
            text,
            TargetSpec::Fixed(expr),
            "eval_date_offset",
        );
    }

    for _ in 0..rc(120, 12) {
        let wi = pick_w(&mut rng);
        let (cat_txt, cat_ir) = *pick(CATS, &mut rng);
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let (when_txt, when_ir) = *pick(
            &[
                ("this week", "this week"),
                ("last week", "last week"),
                ("this month", "this month"),
                ("last month", "last month"),
                (m_disp, m_canon),
            ],
            &mut rng,
        );
        let tmpl = pick_tmpl(bank, "eval_select_per_day", split, &mut rng);
        let text = fill(tmpl, &[("when", when_txt), ("cat", cat_txt)]);
        let q1 = if tmpl.contains("{cat}") {
            select_where(
                "sum(amount)",
                "txn",
                &format!(
                    "flow = 'out' AND about({}) AND during('{when_ir}')",
                    sq(cat_ir)
                ),
            )
        } else {
            select_where(
                "sum(amount)",
                "txn",
                &format!("flow = 'out' AND during('{when_ir}')"),
            )
        };
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S6,
            wi,
            text,
            TargetSpec::Fixed(format!("$1 = {q1}; EVAL $1 / days('{when_ir}')")),
            "eval_select_per_day",
        );
    }

    for (fam, cnt_tr, cnt_ev) in [
        ("chat_compose", 160, 14),
        ("chat_howto", 160, 14),
        ("chat_knowledge", 160, 14),
        ("chat_live_weather_news", 130, 12),
    ] {
        for _ in 0..rc(cnt_tr, cnt_ev) {
            let wi = pick_w(&mut rng);
            let draft_topic = *pick(draft_topics, &mut rng);
            let howto = *pick(howtos, &mut rng);
            let topic = *pick(knowledge, &mut rng);
            let city = *pick(chat_cities, &mut rng);
            let text = fill(
                pick_tmpl(bank, fam, split, &mut rng),
                &[
                    ("draft_topic", draft_topic),
                    ("howto", howto),
                    ("topic", topic),
                    ("city", city),
                ],
            );
            push_s(
                &mut candidates,
                &mut rng,
                Slice::S8,
                wi,
                text,
                TargetSpec::Fixed("CHAT()".to_owned()),
                "chat",
            );
        }
    }

    for _ in 0..rc(70, 7) {
        let wi = pick_w(&mut rng);
        let text = pick_tmpl(bank, "chat_smalltalk", split, &mut rng).to_owned();
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S8,
            wi,
            text,
            TargetSpec::Fixed("CHAT()".to_owned()),
            false,
            "chat",
        );
    }

    for _ in 0..rc(220, 18) {
        let wi = if is_train && !base_train_positions.is_empty() {
            base_train_positions[rng.gen_range(base_train_positions.len())]
        } else {
            pick_w(&mut rng)
        };
        let w = &worlds[wi];
        let Some(tmpl) = bank.pick_matching("clarify_twin_person", split, &mut rng, |t| {
            let low = t.to_ascii_lowercase();
            ![
                "remove",
                "delete",
                "trash",
                "update",
                "edit",
                "save ",
                "add ",
                "record",
                "log ",
                "jot ",
                "amend",
                "obsolete",
                "put ",
                "handed",
                "card note",
                "switched",
            ]
            .iter()
            .any(|bad| low.contains(bad))
        }) else {
            continue;
        };
        let low = tmpl.to_ascii_lowercase();
        let col = if low.contains("bday") || low.contains("birthday") {
            "birthday"
        } else if low.contains("email") || low.contains("mail id") {
            "email"
        } else if low.contains("number") || low.contains("digits") {
            "phone"
        } else {
            "*"
        };
        let text = fill(tmpl, &[("twin", w.spec.twin_first.as_str())]);
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                col,
                "person",
                &format!("about({})", sq(w.spec.twin_first.as_str())),
            )),
            true,
            "twin_read",
        );
    }

    for (fam, cnt_tr, cnt_ev) in [
        ("clarify_vague", 145, 10),
        ("clarify_missing_slot", 135, 10),
        ("clarify_unsupported_action", 240, 16),
    ] {
        for _ in 0..rc(cnt_tr, cnt_ev) {
            let wi = pick_w(&mut rng);
            let text = pick_tmpl(bank, fam, split, &mut rng).to_owned();
            push_rep(
                &mut candidates,
                &mut rng,
                Slice::S8,
                wi,
                text,
                TargetSpec::Fixed("CLARIFY()".to_owned()),
                false,
                fam,
            );
        }
    }

    for _ in 0..rc(90, 9) {
        let wi = pick_w(&mut rng);
        let (tm_txt, tm_ir) = *pick(TIMES, &mut rng);
        let ev = *pick(new_events, &mut rng);
        let text = fill(
            pick_tmpl(bank, "followup_pending_time", split, &mut rng),
            &[("time", tm_txt)],
        );
        let prev = write(
            schema,
            "event.add",
            [
                ("title", sq(ev)),
                ("starts", "at('tomorrow 14:00')".to_owned()),
            ],
        )?;
        candidates.push(Candidate {
            slice: Slice::S7,
            world_idx: wi,
            anchor: random_anchor(&mut rng),
            hour: 9,
            minute: 30,
            user_text: text,
            prev_ask: Some(format!("schedule {ev} tomorrow at 2pm")),
            prev_stmt: Some(prev),
            prev_results: Vec::new(),
            prev_val: None,
            focus: None,
            pending: Some(format!("Add event \"{ev}\" tomorrow at 2:00 PM")),
            pending_proposal: Some(Proposal {
                id: "p_ev".to_owned(),
                op: "event.add".to_owned(),
                ready: true,
                destructive: false,
                calls: Vec::new(),
                fields: Vec::new(),
                missing_slots: Vec::new(),
                summary_lines: vec![format!("Add event {ev} tomorrow at 14:00")],
                editor_route: None,
                pre_images: BTreeMap::new(),
            }),
            undo: None,
            extra_actions: Vec::new(),
            ocr_lines: Vec::new(),
            image_card: None,
            target_builder: TargetSpec::Fixed(write(
                schema,
                "event.add",
                [
                    ("title", sq(ev)),
                    ("starts", format!("at('tomorrow {tm_ir}')")),
                ],
            )?),
            allow_repeat_text: true,
            allow_typo: true,
            pair: None,
            tag: "followup_time",
        });
    }

    for _ in 0..rc(80, 8) {
        let wi = pick_w(&mut rng);
        let tk = *pick(new_tasks, &mut rng);
        let (when_txt, when_ir) = *pick(REL_WHENS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "followup_pending_due", split, &mut rng),
            &[("when", when_txt)],
        );
        let prev = write(
            schema,
            "task.add",
            [("title", sq(tk)), ("due", "at('today')".to_owned())],
        )?;
        candidates.push(Candidate {
            slice: Slice::S7,
            world_idx: wi,
            anchor: random_anchor(&mut rng),
            hour: 10,
            minute: 0,
            user_text: text,
            prev_ask: Some(format!("add task {tk} due today")),
            prev_stmt: Some(prev),
            prev_results: Vec::new(),
            prev_val: None,
            focus: None,
            pending: Some(format!("Add task \"{tk}\" due today")),
            pending_proposal: Some(Proposal {
                id: "p_tk".to_owned(),
                op: "task.add".to_owned(),
                ready: true,
                destructive: false,
                calls: Vec::new(),
                fields: Vec::new(),
                missing_slots: Vec::new(),
                summary_lines: vec![format!("Add task {tk} due today")],
                editor_route: None,
                pre_images: BTreeMap::new(),
            }),
            undo: None,
            extra_actions: Vec::new(),
            ocr_lines: Vec::new(),
            image_card: None,
            target_builder: TargetSpec::Fixed(write(
                schema,
                "task.add",
                [("title", sq(tk)), ("due", format!("at('{when_ir}')"))],
            )?),
            allow_repeat_text: true,
            allow_typo: true,
            pair: None,
            tag: "followup_task_due",
        });
    }

    for _ in 0..rc(80, 8) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let shop = w.spec.cafe_name.as_str();
        let old_val = if w.spec.currency == "INR" { 250 } else { 18 };
        let new_val = if w.spec.currency == "INR" {
            180 + rng.gen_range(900)
        } else {
            12 + rng.gen_range(95)
        };
        let (raw_amt, clean_amt) = amt_text(&w.spec, new_val, &mut rng);
        let text = fill(
            pick_tmpl(bank, "followup_pending_amount", split, &mut rng),
            &[("amt", &raw_amt)],
        );
        let prev = write(
            schema,
            "txn.add",
            [
                ("title", sq(shop)),
                ("amount", old_val.to_string()),
                ("flow", "out".to_owned()),
            ],
        )?;
        candidates.push(Candidate {
            slice: Slice::S7,
            world_idx: wi,
            anchor: random_anchor(&mut rng),
            hour: 11,
            minute: 0,
            user_text: text,
            prev_ask: Some(format!("log {}{old_val} at {shop}", w.spec.currency_sym)),
            prev_stmt: Some(prev),
            prev_results: Vec::new(),
            prev_val: None,
            focus: None,
            pending: Some(format!(
                "Add expense \"{shop}\" {}{old_val}",
                w.spec.currency_sym
            )),
            pending_proposal: Some(Proposal {
                id: "p_tx".to_owned(),
                op: "txn.add".to_owned(),
                ready: true,
                destructive: false,
                calls: Vec::new(),
                fields: Vec::new(),
                missing_slots: Vec::new(),
                summary_lines: vec![format!(
                    "Add expense {shop} {}{old_val}",
                    w.spec.currency_sym
                )],
                editor_route: None,
                pre_images: BTreeMap::new(),
            }),
            undo: None,
            extra_actions: Vec::new(),
            ocr_lines: Vec::new(),
            image_card: None,
            target_builder: TargetSpec::Fixed(write(
                schema,
                "txn.add",
                [
                    ("title", sq(shop)),
                    ("amount", clean_amt),
                    ("flow", "out".to_owned()),
                ],
            )?),
            allow_repeat_text: true,
            allow_typo: true,
            pair: None,
            tag: "followup_txn_amt",
        });
    }

    for _ in 0..rc(80, 8) {
        let wi = pick_w(&mut rng);
        let old_t = *pick(new_tasks, &mut rng);
        let new_t = *pick(new_tasks, &mut rng);
        if old_t == new_t {
            continue;
        }
        let text = fill(
            pick_tmpl(bank, "followup_pending_title", split, &mut rng),
            &[("title", new_t)],
        );
        let prev = write(
            schema,
            "task.add",
            [("title", sq(old_t)), ("due", "at('tomorrow')".to_owned())],
        )?;
        candidates.push(Candidate {
            slice: Slice::S7,
            world_idx: wi,
            anchor: random_anchor(&mut rng),
            hour: 13,
            minute: 0,
            user_text: text,
            prev_ask: Some(format!("remind me to {old_t} tomorrow")),
            prev_stmt: Some(prev),
            prev_results: Vec::new(),
            prev_val: None,
            focus: None,
            pending: Some(format!("Add task \"{old_t}\" due tomorrow")),
            pending_proposal: Some(Proposal {
                id: "p_ren".to_owned(),
                op: "task.add".to_owned(),
                ready: true,
                destructive: false,
                calls: Vec::new(),
                fields: Vec::new(),
                missing_slots: Vec::new(),
                summary_lines: vec![format!("Add task {old_t} due tomorrow")],
                editor_route: None,
                pre_images: BTreeMap::new(),
            }),
            undo: None,
            extra_actions: Vec::new(),
            ocr_lines: Vec::new(),
            image_card: None,
            target_builder: TargetSpec::Fixed(write(
                schema,
                "task.add",
                [("title", sq(new_t)), ("due", "at('tomorrow')".to_owned())],
            )?),
            allow_repeat_text: true,
            allow_typo: true,
            pair: None,
            tag: "followup_rename",
        });
    }

    for _ in 0..rc(220, 18) {
        let wi = pick_w(&mut rng);
        let (prev_ir, target_ir_when, anchor) = if rng.gen_range(4) == 0 {
            ("this month", "last month", random_anchor(&mut rng))
        } else {
            let p_idx = rng.gen_range(MONTH_NUM_IR.len());
            let (p_num, _, p_canon) = MONTH_NUM_IR[p_idx];
            let (_, _, t_canon) = MONTH_NUM_IR[(p_idx + 11) % 12];
            let anchor_year = if p_num == 12 {
                2026
            } else if rng.gen_range(2) == 0 {
                2025
            } else {
                2026
            };
            let anchor_m = if p_num == 12 { 1 } else { p_num + 1 };
            let day = 2 + rng.gen_range(24) as i8;
            let dt = Date::new(anchor_year, anchor_m as i8, day)
                .unwrap_or_else(|_| Date::constant(2026, 6, 15));
            (p_canon, t_canon, dt)
        };
        let (_, cat_ir) = *pick(CATS, &mut rng);
        let text = pick_tmpl(bank, "followup_month_before", split, &mut rng).to_owned();
        let (prev_stmt, next_stmt, prev_ask) = match rng.gen_range(3) {
            0 => (
                select_where(
                    "sum(amount)",
                    "txn",
                    &format!(
                        "flow = 'out' AND about({}) AND during('{prev_ir}')",
                        sq(cat_ir)
                    ),
                ),
                select_where(
                    "sum(amount)",
                    "txn",
                    &format!(
                        "flow = 'out' AND about({}) AND during('{target_ir_when}')",
                        sq(cat_ir)
                    ),
                ),
                format!("how much did I spend on {cat_ir} in {prev_ir}"),
            ),
            1 => (
                select_where(
                    "*",
                    "budget",
                    &format!("about({}) AND during('{prev_ir}')", sq(cat_ir)),
                ),
                select_where(
                    "*",
                    "budget",
                    &format!("about({}) AND during('{target_ir_when}')", sq(cat_ir)),
                ),
                format!("show my {cat_ir} budget for {prev_ir}"),
            ),
            _ => (
                select_where(
                    "sum(distance_m)",
                    "workout",
                    &format!("during('{prev_ir}')"),
                ),
                select_where(
                    "sum(distance_m)",
                    "workout",
                    &format!("during('{target_ir_when}')"),
                ),
                format!("how far did I work out in {prev_ir}"),
            ),
        };
        candidates.push(Candidate {
            slice: Slice::S7,
            world_idx: wi,
            anchor,
            hour: 11,
            minute: 0,
            user_text: text,
            prev_ask: Some(prev_ask),
            prev_stmt: Some(prev_stmt),
            prev_results: Vec::new(),
            prev_val: None,
            focus: None,
            pending: None,
            pending_proposal: None,
            undo: None,
            extra_actions: Vec::new(),
            ocr_lines: Vec::new(),
            image_card: None,
            target_builder: TargetSpec::Fixed(next_stmt),
            allow_repeat_text: true,
            allow_typo: true,
            pair: None,
            tag: "followup_month_before",
        });
    }

    for (fam, target, needs_undo, needs_pending, needs_focus, tag, cnt_tr, cnt_ev) in [
        (
            "followup_more",
            "MORE()".to_owned(),
            false,
            false,
            false,
            "followup_more",
            120,
            10,
        ),
        (
            "followup_undo",
            "UNDO()".to_owned(),
            true,
            false,
            false,
            "followup_undo",
            120,
            10,
        ),
        (
            "followup_cancel",
            "CANCEL()".to_owned(),
            false,
            true,
            false,
            "followup_cancel",
            120,
            10,
        ),
        (
            "followup_focus_complete",
            write(schema, "task.complete", [("id", "ref(it)".to_owned())])?,
            false,
            false,
            true,
            "followup_focus",
            85,
            7,
        ),
        (
            "followup_focus_star",
            write(schema, "flag.set/starred", [("id", "ref(it)".to_owned())])?,
            false,
            false,
            true,
            "followup_focus",
            85,
            7,
        ),
        (
            "followup_focus_trash",
            write(schema, "entity.trash", [("id", "ref(it)".to_owned())])?,
            false,
            false,
            true,
            "followup_focus",
            85,
            7,
        ),
    ] {
        for _ in 0..rc(cnt_tr, cnt_ev) {
            let wi = pick_w(&mut rng);
            let w = &worlds[wi];
            let tk = w.spec.tasks.iter().find(|t| !t.done && !t.trashed).unwrap();
            let text = pick_tmpl(bank, fam, split, &mut rng).to_owned();
            candidates.push(Candidate {
                slice: Slice::S7,
                world_idx: wi,
                anchor: random_anchor(&mut rng),
                hour: 12,
                minute: 0,
                user_text: text,
                prev_ask: if !needs_undo && !needs_pending && !needs_focus {
                    Some("show my open tasks".to_owned())
                } else {
                    None
                },
                prev_stmt: if !needs_undo && !needs_pending && !needs_focus {
                    Some(select_where("*", "task", "status = 'open'"))
                } else {
                    None
                },
                prev_results: Vec::new(),
                prev_val: None,
                focus: needs_focus.then(|| ("task".to_owned(), tk.title.to_owned())),
                pending: needs_pending.then(|| format!("Add task \"{}\"", tk.title)),
                pending_proposal: needs_pending.then(|| Proposal {
                    id: "p1".to_owned(),
                    op: "task.add".to_owned(),
                    ready: true,
                    destructive: false,
                    calls: Vec::new(),
                    fields: Vec::new(),
                    missing_slots: Vec::new(),
                    summary_lines: vec![format!("Add task {}", tk.title)],
                    editor_route: None,
                    pre_images: BTreeMap::new(),
                }),
                undo: needs_undo.then(|| "Marked task done".to_owned()),
                extra_actions: Vec::new(),
                ocr_lines: Vec::new(),
                image_card: None,
                target_builder: TargetSpec::Fixed(target.to_owned()),
                allow_repeat_text: true,
                allow_typo: false,
                pair: None,
                tag,
            });
        }
    }

    for (fam, guide_id, slice, cnt_tr, cnt_ev) in [
        ("guide_backup", "backup.troubleshoot", Slice::S9, 76, 10),
        ("guide_gateway", "gateway.setup", Slice::S9, 76, 10),
        ("guide_health", "health.permissions", Slice::S9, 76, 10),
        ("guide_locker_create", "locker.create", Slice::S5, 195, 14),
        ("guide_locker_export", "locker.export", Slice::S5, 85, 10),
        ("guide_privacy", "privacy.local_first", Slice::S9, 76, 10),
        ("guide_restore", "vault.restore", Slice::S9, 76, 10),
    ] {
        for _ in 0..rc(cnt_tr, cnt_ev) {
            let wi = pick_w(&mut rng);
            let text = pick_tmpl(bank, fam, split, &mut rng).to_owned();
            push_rep(
                &mut candidates,
                &mut rng,
                slice,
                wi,
                text,
                TargetSpec::Fixed(format!("OPEN(\"{guide_id}\")")),
                true,
                "guide",
            );
        }
    }

    for (fam, target_ir, anchor_date) in [
        (
            "bulk_cancel_tomorrow",
            write(
                schema,
                "event.cancel",
                [("id", subquery_ids("event", Some("during('tomorrow')")))],
            )?,
            Date::constant(2026, 6, 17),
        ),
        (
            "bulk_star_overdue",
            write(
                schema,
                "flag.set/starred",
                [(
                    "id",
                    subquery_ids("task", Some("status = 'open' AND during('overdue')")),
                )],
            )?,
            Date::constant(2026, 6, 15),
        ),
        (
            "bulk_trash_done",
            write(
                schema,
                "entity.trash",
                [("id", subquery_ids("task", Some("status = 'done'")))],
            )?,
            Date::constant(2026, 6, 15),
        ),
    ] {
        for _ in 0..rc(32, 6) {
            let wi = pick_w(&mut rng);
            let text = pick_tmpl(bank, fam, split, &mut rng).to_owned();
            candidates.push(Candidate {
                slice: Slice::S12,
                world_idx: wi,
                anchor: anchor_date,
                hour: 10,
                minute: 0,
                user_text: text,
                prev_ask: None,
                prev_stmt: None,
                prev_results: Vec::new(),
                prev_val: None,
                focus: None,
                pending: None,
                pending_proposal: None,
                undo: None,
                extra_actions: Vec::new(),
                ocr_lines: Vec::new(),
                image_card: None,
                target_builder: TargetSpec::Fixed(target_ir.to_owned()),
                allow_repeat_text: true,
                allow_typo: false,
                pair: None,
                tag: "bulk",
            });
        }
    }

    for _ in 0..rc(150, 14) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        match rng.gen_range(4) {
            0 => {
                let shop = w.spec.cafe_name.as_str();
                let base_val = if w.spec.currency == "INR" {
                    350 + rng.gen_range(900)
                } else {
                    12 + rng.gen_range(45)
                };
                let amt = format!("{}{base_val}", w.spec.currency_sym);
                let dt = "2026-06-14";
                let lines = vec![
                    format!("STORE: {shop}"),
                    format!("DATE: {dt}"),
                    format!("TOTAL: {amt}"),
                ]
                .into_iter()
                .map(|l| inject_ocr_noise(&l, &mut rng))
                .collect();
                let text = pick_tmpl(bank, "vision_receipt", split, &mut rng).to_owned();
                candidates.push(Candidate {
                    slice: Slice::S10,
                    world_idx: wi,
                    anchor: random_anchor(&mut rng),
                    hour: 12,
                    minute: 0,
                    user_text: text,
                    prev_ask: None,
                    prev_stmt: None,
                    prev_results: Vec::new(),
                    prev_val: None,
                    focus: None,
                    pending: None,
                    pending_proposal: None,
                    undo: None,
                    extra_actions: Vec::new(),
                    ocr_lines: lines,
                    image_card: Some((CardKind::Receipt, format!("RECEIPT {shop}"))),
                    target_builder: TargetSpec::Fixed(write(
                        schema,
                        "txn.add",
                        [
                            ("title", sq(shop)),
                            ("amount", base_val.to_string()),
                            ("flow", "out".to_owned()),
                            ("posted_on", format!("at('{dt}')")),
                        ],
                    )?),
                    allow_repeat_text: true,
                    allow_typo: false,
                    pair: None,
                    tag: "vision_receipt",
                });
            }
            1 => {
                let (name, phone, email) = *pick(new_people, &mut rng);
                let lines = vec![
                    name.to_uppercase(),
                    format!("PHONE: {phone}"),
                    format!("EMAIL: {email}"),
                ]
                .into_iter()
                .map(|l| inject_ocr_noise(&l, &mut rng))
                .collect();
                let text = pick_tmpl(bank, "vision_contact", split, &mut rng).to_owned();
                candidates.push(Candidate {
                    slice: Slice::S10,
                    world_idx: wi,
                    anchor: random_anchor(&mut rng),
                    hour: 14,
                    minute: 0,
                    user_text: text,
                    prev_ask: None,
                    prev_stmt: None,
                    prev_results: Vec::new(),
                    prev_val: None,
                    focus: None,
                    pending: None,
                    pending_proposal: None,
                    undo: None,
                    extra_actions: Vec::new(),
                    ocr_lines: lines,
                    image_card: Some((CardKind::BusinessCard, name.to_owned())),
                    target_builder: TargetSpec::MultiDo(vec![
                        StepSpec {
                            op: "person.add",
                            args: vec![ArgSpec::Raw("title", sq(name))],
                        },
                        StepSpec {
                            op: "person.save_contact_point",
                            args: vec![
                                ArgSpec::Raw("id", "$1".to_owned()),
                                ArgSpec::Raw("kind", "'phone'".to_owned()),
                                ArgSpec::Raw("value", sq(phone)),
                            ],
                        },
                    ]),
                    allow_repeat_text: true,
                    allow_typo: false,
                    pair: None,
                    tag: "vision_contact",
                });
            }
            2 => {
                let net = *pick(
                    &["MapleGuest", "HarborWifi", "CedarNet", "LoomHouse"],
                    &mut rng,
                );
                let code = 2100 + rng.gen_range(7000);
                let body = format!("WIFI: {net} CODE: {code}");
                let text = pick_tmpl(bank, "vision_wifi", split, &mut rng).to_owned();
                candidates.push(Candidate {
                    slice: Slice::S10,
                    world_idx: wi,
                    anchor: random_anchor(&mut rng),
                    hour: 16,
                    minute: 0,
                    user_text: text,
                    prev_ask: None,
                    prev_stmt: None,
                    prev_results: Vec::new(),
                    prev_val: None,
                    focus: None,
                    pending: None,
                    pending_proposal: None,
                    undo: None,
                    extra_actions: Vec::new(),
                    ocr_lines: vec![body.clone()],
                    image_card: Some((CardKind::NoteCard, net.to_owned())),
                    target_builder: TargetSpec::Fixed(write(
                        schema,
                        "note.add",
                        [("title", sq(&format!("{net} Wifi"))), ("body", sq(&body))],
                    )?),
                    allow_repeat_text: true,
                    allow_typo: false,
                    pair: None,
                    tag: "vision_wifi",
                });
            }
            _ => {
                let appt = *pick(&["Dental Checkup", "Eye Exam", "Physio Followup"], &mut rng);
                let (tm_txt, tm_ir) = *pick(TIMES, &mut rng);
                let lines = vec![appt.to_owned(), format!("WHEN: tomorrow {tm_txt}")];
                let text = pick_tmpl(bank, "vision_appt", split, &mut rng).to_owned();
                candidates.push(Candidate {
                    slice: Slice::S10,
                    world_idx: wi,
                    anchor: random_anchor(&mut rng),
                    hour: 10,
                    minute: 0,
                    user_text: text,
                    prev_ask: None,
                    prev_stmt: None,
                    prev_results: Vec::new(),
                    prev_val: None,
                    focus: None,
                    pending: None,
                    pending_proposal: None,
                    undo: None,
                    extra_actions: Vec::new(),
                    ocr_lines: lines,
                    image_card: Some((CardKind::AppointmentCard, appt.to_owned())),
                    target_builder: TargetSpec::Fixed(write(
                        schema,
                        "event.add",
                        [
                            ("title", sq(appt)),
                            ("starts", format!("at('tomorrow {tm_ir}')")),
                        ],
                    )?),
                    allow_repeat_text: true,
                    allow_typo: false,
                    pair: None,
                    tag: "vision_appt",
                });
            }
        }
    }

    for i in 0..rc(420, 30) {
        let wi = pick_w(&mut rng);
        let (text, card, target) = s11_card_set(split, i, &mut rng)?;
        candidates.push(Candidate {
            slice: Slice::S11,
            world_idx: wi,
            anchor: random_anchor(&mut rng),
            hour: 10,
            minute: 0,
            user_text: text,
            prev_ask: None,
            prev_stmt: None,
            prev_results: Vec::new(),
            prev_val: None,
            focus: None,
            pending: None,
            pending_proposal: None,
            undo: None,
            extra_actions: vec![card],
            ocr_lines: Vec::new(),
            image_card: None,
            target_builder: TargetSpec::Fixed(target),
            allow_repeat_text: true,
            allow_typo: false,
            pair: None,
            tag: "s11",
        });
    }

    for _ in 0..rc(95, 26) {
        let wi = pick_w(&mut rng);
        let (text, card, target) = s11_card_set(split, 3, &mut rng)?;
        candidates.push(Candidate {
            slice: Slice::S11,
            world_idx: wi,
            anchor: random_anchor(&mut rng),
            hour: 10,
            minute: 0,
            user_text: text,
            prev_ask: None,
            prev_stmt: None,
            prev_results: Vec::new(),
            prev_val: None,
            focus: None,
            pending: None,
            pending_proposal: None,
            undo: None,
            extra_actions: vec![card],
            ocr_lines: Vec::new(),
            image_card: None,
            target_builder: TargetSpec::Fixed(target),
            allow_repeat_text: true,
            allow_typo: false,
            pair: None,
            tag: "s11_pet_care",
        });
    }

    for _ in 0..rc(150, 14) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let Some(menu_item) = w.entities.by_key.get("cafe_menu").cloned() else {
            continue;
        };
        let text = fill(
            pick_tmpl(bank, "contrast_doc_menu_price", split, &mut rng),
            &[
                ("cafe", w.spec.cafe_name.as_str()),
                ("item", w.spec.cafe_menu_item.as_str()),
            ],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::SelectMatch {
                table: "document",
                cols: "*",
                kind: "document",
                item: menu_item,
                template: "about({h})".to_owned(),
                fallback_ref_in_text: Some(w.spec.cafe_name.clone()),
            },
            "contrast_doc_menu_price",
        );
    }

    for _ in 0..rc(110, 10) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let Some(itin_item) = w.entities.by_key.get(&w.spec.itinerary_doc_key).cloned() else {
            continue;
        };
        let day_lbl = pick(&w.spec.trip_day_labels, &mut rng);
        let text = fill(
            pick_tmpl(bank, "contrast_doc_trip_plan", split, &mut rng),
            &[
                ("trip", w.spec.trip_name.as_str()),
                ("day", day_lbl.as_str()),
            ],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::SelectMatch {
                table: "document",
                cols: "*",
                kind: "document",
                item: itin_item,
                template: "about({h})".to_owned(),
                fallback_ref_in_text: Some(w.spec.trip_name.clone()),
            },
            "contrast_doc_trip_plan",
        );
    }

    for _ in 0..rc(110, 10) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        if w.spec.doc_clause_refs.is_empty() {
            continue;
        }
        let (doc_key, topic) = pick(&w.spec.doc_clause_refs, &mut rng);
        let Some(doc_item) = w.entities.by_key.get(doc_key).cloned() else {
            continue;
        };
        let surface = partial_ref(&doc_item.title, &mut rng, is_train);
        let text = fill(
            pick_tmpl(bank, "contrast_doc_clause_lookup", split, &mut rng),
            &[("doc", surface.as_str()), ("topic", topic.as_str())],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::SelectMatch {
                table: "document",
                cols: "*",
                kind: "document",
                item: doc_item,
                template: "about({h})".to_owned(),
                fallback_ref_in_text: Some(surface),
            },
            "contrast_doc_clause_lookup",
        );
    }

    for _ in 0..rc(400, 22) {
        let wi = pick_w(&mut rng);
        let (anchor, when_txt, when_ir) = *pick(
            &[
                (Date::constant(2026, 6, 15), "yesterday", "yesterday"),
                (Date::constant(2026, 6, 14), "today", "today"),
                (Date::constant(2026, 6, 16), "sunday", "last sunday"),
                (Date::constant(2026, 6, 17), "last sunday", "last sunday"),
                (Date::constant(2026, 6, 15), "saturday", "last saturday"),
                (
                    Date::constant(2026, 6, 18),
                    "last saturday",
                    "last saturday",
                ),
            ],
            &mut rng,
        );
        let text = fill(
            pick_tmpl(bank, "contrast_note_diary_past", split, &mut rng),
            &[("when", when_txt)],
        );
        candidates.push(Candidate {
            slice: Slice::S2,
            world_idx: wi,
            anchor,
            hour: 10,
            minute: 0,
            user_text: text,
            prev_ask: None,
            prev_stmt: None,
            prev_results: Vec::new(),
            prev_val: None,
            focus: None,
            pending: None,
            pending_proposal: None,
            undo: None,
            extra_actions: Vec::new(),
            ocr_lines: Vec::new(),
            image_card: None,
            target_builder: TargetSpec::Fixed(select_where(
                "*",
                "note",
                &format!("journal_on = at('{when_ir}')"),
            )),
            allow_repeat_text: true,
            allow_typo: true,
            pair: None,
            tag: "contrast_note_diary_past",
        });
    }

    for _ in 0..rc(340, 20) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let people: Vec<_> = w
            .spec
            .people
            .iter()
            .filter(|p| !p.trashed && !p.title.starts_with(&w.spec.twin_first))
            .collect();
        let p = people[rng.gen_range(people.len())];
        let Some(p_item) = w.entities.by_key.get(&p.key).cloned() else {
            continue;
        };
        let (when_txt, when_ir) = *pick(REL_TIMED_WHENS, &mut rng);
        let (tm_txt, tm_ir) = *pick(TIMES, &mut rng);
        let p_surf = if is_train && rng.gen_range(2) == 0 {
            p.given.as_str()
        } else {
            p.title.as_str()
        };
        let tmpl = pick_tmpl(bank, "contrast_future_plan_vs_touch", split, &mut rng);
        let low_tmpl = tmpl.to_ascii_lowercase();
        let ev_title = if low_tmpl.contains("coffee") {
            "Coffee"
        } else if low_tmpl.contains("call") {
            "Call"
        } else if low_tmpl.contains("dinner") {
            "Dinner"
        } else if low_tmpl.contains("lunch") {
            "Lunch"
        } else if low_tmpl.contains("walk") {
            "Walk"
        } else if low_tmpl.contains("sync") {
            "Sync"
        } else {
            "Meeting"
        };
        let text = fill(tmpl, &[("p", p_surf), ("when", when_txt), ("time", tm_txt)]);
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "event.add",
                args: vec![
                    ArgSpec::Raw("title", sq(ev_title)),
                    ArgSpec::Raw("starts", format!("at('{when_ir} {tm_ir}')")),
                    ArgSpec::EntityRef {
                        field: "guests",
                        kind: "person",
                        item: p_item,
                        fallback_name: Some(p_surf.to_owned()),
                    },
                ],
            },
            "contrast_future_plan_vs_touch",
        );
    }

    for _ in 0..rc(140, 12) {
        let wi = pick_w(&mut rng);
        let ev = *pick(new_events, &mut rng);
        let (when_txt, when_ir) = *pick(REL_TIMED_WHENS, &mut rng);
        let (tm_txt, tm_ir) = *pick(TIMES, &mut rng);
        let text = fill(
            pick_tmpl(bank, "contrast_question_free_vs_book", split, &mut rng),
            &[("ev", ev), ("when", when_txt), ("time", tm_txt)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S2,
            wi,
            text,
            TargetSpec::Fixed(select_scalar(&format!("free_at('{when_ir} {tm_ir}')"))),
            "contrast_question_free_vs_book",
        );
    }

    for _ in 0..rc(150, 11) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let people: Vec<_> = w
            .spec
            .people
            .iter()
            .filter(|p| !p.trashed && !p.title.starts_with(&w.spec.twin_first))
            .collect();
        let p = people[rng.gen_range(people.len())];
        let Some(p_item) = w.entities.by_key.get(&p.key).cloned() else {
            continue;
        };
        let (_, phone, email) = *pick(new_people, &mut rng);
        let tmpl = pick_tmpl(bank, "contrast_fact_write_contact", split, &mut rng);
        let (kind_lit, val) = if tmpl.contains("{email}") {
            ("'email'", email)
        } else {
            ("'phone'", phone)
        };
        let p_surf = if is_train && rng.gen_range(2) == 0 {
            p.given.as_str()
        } else {
            p.title.as_str()
        };
        let text = fill(tmpl, &[("p", p_surf), ("phone", phone), ("email", email)]);
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "person.save_contact_point",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "person",
                        item: p_item,
                        fallback_name: Some(p_surf.to_owned()),
                    },
                    ArgSpec::Raw("kind", kind_lit.to_owned()),
                    ArgSpec::Raw("value", sq(val)),
                ],
            },
            "contrast_fact_write_contact",
        );
    }

    for _ in 0..rc(190, 12) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let lists: Vec<_> = w
            .spec
            .notes
            .iter()
            .filter(|n| !n.trashed && !n.checklist_items.is_empty())
            .collect();
        if lists.is_empty() {
            continue;
        }
        let nt = lists[rng.gen_range(lists.len())];
        let Some(nt_item) = w.entities.by_key.get(&nt.key).cloned() else {
            continue;
        };
        let i1 = rng.gen_range(NEW_ITEMS.len());
        let i2 = (i1 + 1 + rng.gen_range(NEW_ITEMS.len() - 1)) % NEW_ITEMS.len();
        let it1 = NEW_ITEMS[i1];
        let it2 = NEW_ITEMS[i2];
        let text = fix_list_list(fill(
            pick_tmpl(bank, "contrast_fact_write_shopping", split, &mut rng),
            &[("nt", nt.title.as_str()), ("item1", it1), ("item2", it2)],
        ));
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "note.append",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "note",
                        item: nt_item,
                        fallback_name: Some(nt.title.clone()),
                    },
                    ArgSpec::Raw("items", writes::items([it1, it2])),
                ],
            },
            "contrast_fact_write_shopping",
        );
    }

    for _ in 0..rc(190, 12) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let tasks: Vec<_> = w
            .spec
            .tasks
            .iter()
            .filter(|t| !t.done && !t.trashed)
            .collect();
        if tasks.is_empty() {
            continue;
        }
        let tk = tasks[rng.gen_range(tasks.len())];
        let Some(tk_item) = w.entities.by_key.get(&tk.key).cloned() else {
            continue;
        };
        let surface = partial_ref(&tk.title, &mut rng, is_train);
        let text = fill(
            pick_tmpl(bank, "contrast_fact_write_done", split, &mut rng),
            &[("t", surface.as_str())],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "task.complete",
                args: vec![ArgSpec::EntityRef {
                    field: "id",
                    kind: "task",
                    item: tk_item,
                    fallback_name: Some(surface),
                }],
            },
            "contrast_fact_write_done",
        );
    }

    for _ in 0..rc(240, 14) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let acct = w.entities.account_ids[0].clone();
        let shop = *pick(
            &[
                w.spec.cafe_name.as_str(),
                w.spec.grocery_shop.as_str(),
                w.spec.freq_shop.as_str(),
                w.spec.pharmacy_shop.as_str(),
                w.spec.transit_shop.as_str(),
            ],
            &mut rng,
        );
        let base_val = if w.spec.currency == "INR" {
            90 + rng.gen_range(1200)
        } else {
            6 + rng.gen_range(85)
        };
        let (raw_amt, clean_amt) = amt_text(&w.spec, base_val, &mut rng);
        let (wd_disp, wd_ir) = *pick(WEEKDAYS, &mut rng);
        let (when_txt, when_ir) = pick(
            &[
                ("today", "today".to_owned()),
                ("yesterday", "yesterday".to_owned()),
                (wd_disp, format!("last {wd_ir}")),
            ],
            &mut rng,
        )
        .clone();
        let text = fill(
            pick_tmpl(bank, "contrast_fact_write_cash_spend", split, &mut rng),
            &[
                ("amt", raw_amt.as_str()),
                ("shop", shop),
                ("when", when_txt),
            ],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "txn.add",
                args: vec![
                    ArgSpec::Raw("title", sq(shop)),
                    ArgSpec::Raw("amount", clean_amt),
                    ArgSpec::Raw("flow", "out".to_owned()),
                    ArgSpec::Raw("posted_on", format!("at('{when_ir}')")),
                    ArgSpec::EntityRef {
                        field: "account_id",
                        kind: "account",
                        item: acct,
                        fallback_name: None,
                    },
                ],
            },
            "contrast_fact_write_cash_spend",
        );
    }

    for _ in 0..rc(160, 12) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let shop = *pick(
            &[
                w.spec.cafe_name.as_str(),
                w.spec.grocery_shop.as_str(),
                w.spec.freq_shop.as_str(),
                w.spec.pharmacy_shop.as_str(),
            ],
            &mut rng,
        );
        let base_val = if w.spec.currency == "INR" {
            150 + rng.gen_range(1800)
        } else {
            10 + rng.gen_range(120)
        };
        let (raw_amt, clean_amt) = amt_text(&w.spec, base_val, &mut rng);
        let t = *pick(new_tasks, &mut rng);
        let (when_txt, when_ir) = *pick(REL_WHENS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "contrast_compound_two_step", split, &mut rng),
            &[
                ("amt", raw_amt.as_str()),
                ("shop", shop),
                ("t", t),
                ("when", when_txt),
            ],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::MultiDo(vec![
                StepSpec {
                    op: "txn.add",
                    args: vec![
                        ArgSpec::Raw("title", sq(shop)),
                        ArgSpec::Raw("amount", clean_amt),
                        ArgSpec::Raw("flow", "out".to_owned()),
                    ],
                },
                StepSpec {
                    op: "task.add",
                    args: vec![
                        ArgSpec::Raw("title", sq(t)),
                        ArgSpec::Raw("due", format!("at('{when_ir}')")),
                    ],
                },
            ]),
            "contrast_compound_two_step",
        );
    }

    for _ in 0..rc(520, 30) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let topic = pick(&w.spec.chat_distractor_topics, &mut rng);
        let text = fill(
            pick_tmpl(bank, "contrast_chat_with_distractors", split, &mut rng),
            &[("topic", topic.as_str())],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S8,
            wi,
            text,
            TargetSpec::Fixed("CHAT()".to_owned()),
            "contrast_chat_with_distractors",
        );
    }

    for _ in 0..rc(120, 10) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let base_val = if w.spec.currency == "INR" {
            180 + rng.gen_range(950)
        } else {
            12 + rng.gen_range(80)
        };
        let (raw_amt, clean_amt) = amt_text(&w.spec, base_val, &mut rng);
        let shop = w.spec.ambiguous_shop.as_str();
        let text = fill(
            pick_tmpl(bank, "clarify_ambiguous_payment", split, &mut rng),
            &[("shop", shop), ("amt", raw_amt.as_str())],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Fixed(write(
                schema,
                "txn.edit",
                [("id", format!("ref({})", sq(shop))), ("amount", clean_amt)],
            )?),
            "ambiguous_payment_edit",
        );
    }

    for _ in 0..rc(120, 10) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let Some(tmpl) = bank.pick_matching("clarify_ambiguous_event", split, &mut rng, |t| {
            let low = t.to_ascii_lowercase();
            [
                "cancel",
                "delete",
                "remove",
                "drop",
                "clear",
                "wipe",
                "bin ",
                "scrap",
                "skip",
                "call off",
                "take ",
                "no longer",
            ]
            .iter()
            .any(|cue| low.contains(cue))
        }) else {
            continue;
        };
        let ev = w.spec.ambiguous_event_word.as_str();
        let text = fill(tmpl, &[("ev", ev)]);
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Fixed(write(
                schema,
                "event.cancel",
                [("id", format!("ref({})", sq(ev)))],
            )?),
            true,
            "ambiguous_event_cancel",
        );
    }

    for _ in 0..rc(54, 6) {
        let wi = pick_w(&mut rng);
        let item = *pick(NEW_ITEMS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "clarify_ambiguous_list", split, &mut rng),
            &[("item", item)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S8,
            wi,
            text,
            TargetSpec::Fixed("CLARIFY()".to_owned()),
            "clarify_ambiguous_list",
        );
    }

    for _ in 0..rc(190, 15) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let topic = w.spec.ambiguous_topic.as_str();
        let text = fill(
            pick_tmpl(bank, "clarify_ambiguous_cross_kind", split, &mut rng),
            &[("topic", topic)],
        );
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            TargetSpec::Fixed(select_where("*", "vault", &format!("about({})", sq(topic)))),
            true,
            "read_vault_cross_kind",
        );
    }

    for _ in 0..rc(48, 6) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let events: Vec<_> = w
            .spec
            .events
            .iter()
            .filter(|e| !e.trashed && !e.cancelled)
            .collect();
        let ev = events[rng.gen_range(events.len())];
        let text = fill(
            pick_tmpl(bank, "clarify_missing_edit_value", split, &mut rng),
            &[("ev", ev.title.as_str())],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S8,
            wi,
            text,
            TargetSpec::Fixed("CLARIFY()".to_owned()),
            "clarify_missing_edit_value",
        );
    }

    for _ in 0..rc(135, 10) {
        let wi = pick_w(&mut rng);
        let text = pick_tmpl(bank, "clarify_missing_target_pronoun", split, &mut rng).to_owned();
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S8,
            wi,
            text,
            TargetSpec::Fixed("CLARIFY()".to_owned()),
            false,
            "clarify_missing_target_pronoun",
        );
    }

    for _ in 0..rc(105, 8) {
        let wi = pick_w(&mut rng);
        let (cat_txt, _) = *pick(CATS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "clarify_unsupported_analytics", split, &mut rng),
            &[("cat", cat_txt)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S8,
            wi,
            text,
            TargetSpec::Fixed("CLARIFY()".to_owned()),
            "clarify_unsupported_analytics",
        );
    }

    for _ in 0..rc(105, 8) {
        let wi = pick_w(&mut rng);
        let text = pick_tmpl(bank, "clarify_unsupported_column", split, &mut rng).to_owned();
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S8,
            wi,
            text,
            TargetSpec::Fixed("CLARIFY()".to_owned()),
            false,
            "clarify_unsupported_column",
        );
    }

    for _ in 0..rc(85, 7) {
        let wi = pick_w(&mut rng);
        let ev = *pick(new_events, &mut rng);
        let text = fill(
            pick_tmpl(bank, "clarify_missing_who_or_when", split, &mut rng),
            &[("ev", ev)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S8,
            wi,
            text,
            TargetSpec::Fixed("CLARIFY()".to_owned()),
            "clarify_missing_who_or_when",
        );
    }

    for tw_idx in 0..rc(190, 16) {
        let wi = if is_train && !base_train_positions.is_empty() {
            base_train_positions[rng.gen_range(base_train_positions.len())]
        } else {
            pick_w(&mut rng)
        };
        let w = &worlds[wi];
        let twin = w.spec.twin_first.as_str();
        let (tm_txt, tm_ir) = *pick(TIMES, &mut rng);
        if tw_idx % 4 == 0 {
            let Some(tmpl) =
                bank.pick_matching("clarify_ambiguous_twin_write", split, &mut rng, |t| {
                    let low = t.to_ascii_lowercase();
                    [
                        "log chat",
                        "log a catch-up",
                        "record a quick call log",
                        "just got off",
                        "meeting note",
                        "catch-up note",
                        "coffee log",
                        "note {twin_first}",
                        "jot a note",
                        "save a note",
                        "add a catch-up note",
                        "add a quick note",
                        "jot down a call note",
                        "catch-up recorded",
                        "kindly note my catch-up",
                    ]
                    .iter()
                    .any(|pat| low.contains(pat))
                })
            else {
                continue;
            };
            let (wd_disp, wd_ir) = *pick(WEEKDAYS, &mut rng);
            let (when_txt, when_ir) = pick(
                &[
                    ("today", "today".to_owned()),
                    ("yesterday", "yesterday".to_owned()),
                    (wd_disp, format!("last {wd_ir}")),
                ],
                &mut rng,
            )
            .clone();
            let low = tmpl.to_ascii_lowercase();
            let kind_enum = if low.contains("call") || low.contains("phone") {
                "call"
            } else {
                "met-up"
            };
            let text = fill(
                tmpl,
                &[("twin_first", twin), ("when", when_txt), ("time", tm_txt)],
            );
            push_rep(
                &mut candidates,
                &mut rng,
                Slice::S4,
                wi,
                text,
                TargetSpec::Fixed(write(
                    schema,
                    "touch.add",
                    [
                        ("people", format!("ref({})", sq(twin))),
                        ("kind", sq(kind_enum)),
                        ("starts", format!("at('{when_ir}')")),
                    ],
                )?),
                true,
                "twin_write",
            );
        } else {
            let Some(tmpl) =
                bank.pick_matching("clarify_ambiguous_twin_write", split, &mut rng, |t| {
                    let low = t.to_ascii_lowercase();
                    !["log", "note", "record", "jot", "just got off", "catch-up"]
                        .iter()
                        .any(|bad| low.contains(bad))
                })
            else {
                continue;
            };
            let (when_txt, when_ir) = *pick(REL_TIMED_WHENS, &mut rng);
            let low = tmpl.to_ascii_lowercase();
            let ev_kind = if low.contains("coffee") {
                "Coffee chat"
            } else if low.contains("1-on-1") {
                "1-on-1"
            } else if low.contains("briefing") {
                "Briefing"
            } else if low.contains("walkthrough") {
                "Walkthrough"
            } else if low.contains("review") {
                "Review"
            } else if low.contains("check-in") {
                "Check-in"
            } else if low.contains("sync") {
                "Sync"
            } else if low.contains("meeting") || low.contains("meet ") {
                "Meeting"
            } else {
                "Call"
            };
            let ev_title = format!("{ev_kind} with {twin}");
            let text = fill(
                tmpl,
                &[("twin_first", twin), ("when", when_txt), ("time", tm_txt)],
            );
            push_rep(
                &mut candidates,
                &mut rng,
                Slice::S4,
                wi,
                text,
                TargetSpec::Fixed(write(
                    schema,
                    "event.add",
                    [
                        ("title", sq(&ev_title)),
                        ("starts", format!("at('{when_ir} {tm_ir}')")),
                        ("guests", format!("ref({})", sq(twin))),
                    ],
                )?),
                true,
                "twin_write",
            );
        }
    }

    for _ in 0..rc(210, 14) {
        let wi = pick_w(&mut rng);
        let (tm_txt, tm_ir) = *pick(TIMES, &mut rng);
        let text = fill(
            pick_tmpl(bank, "mt_pending_fix_time", split, &mut rng),
            &[("time", tm_txt)],
        );
        if rng.gen_range(2) == 0 {
            let ev = *pick(new_events, &mut rng);
            let prev = write(
                schema,
                "event.add",
                [
                    ("title", sq(ev)),
                    ("starts", "at('tomorrow 14:00')".to_owned()),
                ],
            )?;
            candidates.push(Candidate {
                slice: Slice::S7,
                world_idx: wi,
                anchor: random_anchor(&mut rng),
                hour: 9,
                minute: 30,
                user_text: text,
                prev_ask: Some(format!("add event {ev} tomorrow at 2pm")),
                prev_stmt: Some(prev),
                prev_results: Vec::new(),
                prev_val: None,
                focus: None,
                pending: Some(format!("Add event \"{ev}\" tomorrow at 2:00 PM")),
                pending_proposal: Some(Proposal {
                    id: "mt_ev_t".to_owned(),
                    op: "event.add".to_owned(),
                    ready: true,
                    destructive: false,
                    calls: Vec::new(),
                    fields: Vec::new(),
                    missing_slots: Vec::new(),
                    summary_lines: vec![format!("Add event {ev} tomorrow at 14:00")],
                    editor_route: None,
                    pre_images: BTreeMap::new(),
                }),
                undo: None,
                extra_actions: Vec::new(),
                ocr_lines: Vec::new(),
                image_card: None,
                target_builder: TargetSpec::Fixed(write(
                    schema,
                    "event.add",
                    [
                        ("title", sq(ev)),
                        ("starts", format!("at('tomorrow {tm_ir}')")),
                    ],
                )?),
                allow_repeat_text: true,
                allow_typo: true,
                pair: None,
                tag: "mt_pending_fix_time",
            });
        } else {
            let tk = *pick(new_tasks, &mut rng);
            let prev = write(
                schema,
                "task.add",
                [
                    ("title", sq(tk)),
                    ("due", "at('tomorrow 15:00')".to_owned()),
                ],
            )?;
            candidates.push(Candidate {
                slice: Slice::S7,
                world_idx: wi,
                anchor: random_anchor(&mut rng),
                hour: 9,
                minute: 30,
                user_text: text,
                prev_ask: Some(format!("remind me to {tk} tomorrow at 3pm")),
                prev_stmt: Some(prev),
                prev_results: Vec::new(),
                prev_val: None,
                focus: None,
                pending: Some(format!("Add task \"{tk}\" tomorrow at 3:00 PM")),
                pending_proposal: Some(Proposal {
                    id: "mt_tk_t".to_owned(),
                    op: "task.add".to_owned(),
                    ready: true,
                    destructive: false,
                    calls: Vec::new(),
                    fields: Vec::new(),
                    missing_slots: Vec::new(),
                    summary_lines: vec![format!("Add task {tk} tomorrow at 15:00")],
                    editor_route: None,
                    pre_images: BTreeMap::new(),
                }),
                undo: None,
                extra_actions: Vec::new(),
                ocr_lines: Vec::new(),
                image_card: None,
                target_builder: TargetSpec::Fixed(write(
                    schema,
                    "task.add",
                    [
                        ("title", sq(tk)),
                        ("due", format!("at('tomorrow {tm_ir}')")),
                    ],
                )?),
                allow_repeat_text: true,
                allow_typo: true,
                pair: None,
                tag: "mt_pending_fix_time",
            });
        }
    }

    for _ in 0..rc(210, 14) {
        let wi = pick_w(&mut rng);
        let (when_txt, when_ir) = *pick(REL_WHENS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "mt_pending_fix_date", split, &mut rng),
            &[("when", when_txt)],
        );
        if rng.gen_range(2) == 0 {
            let ev = *pick(new_events, &mut rng);
            let prev = write(
                schema,
                "event.add",
                [
                    ("title", sq(ev)),
                    ("starts", "at('today 10:00')".to_owned()),
                ],
            )?;
            candidates.push(Candidate {
                slice: Slice::S7,
                world_idx: wi,
                anchor: random_anchor(&mut rng),
                hour: 9,
                minute: 0,
                user_text: text,
                prev_ask: Some(format!("book {ev} today at 10am")),
                prev_stmt: Some(prev),
                prev_results: Vec::new(),
                prev_val: None,
                focus: None,
                pending: Some(format!("Add event \"{ev}\" today at 10:00 AM")),
                pending_proposal: Some(Proposal {
                    id: "mt_ev_d".to_owned(),
                    op: "event.add".to_owned(),
                    ready: true,
                    destructive: false,
                    calls: Vec::new(),
                    fields: Vec::new(),
                    missing_slots: Vec::new(),
                    summary_lines: vec![format!("Add event {ev} today at 10:00")],
                    editor_route: None,
                    pre_images: BTreeMap::new(),
                }),
                undo: None,
                extra_actions: Vec::new(),
                ocr_lines: Vec::new(),
                image_card: None,
                target_builder: TargetSpec::Fixed(write(
                    schema,
                    "event.add",
                    [
                        ("title", sq(ev)),
                        ("starts", format!("at('{when_ir} 10:00')")),
                    ],
                )?),
                allow_repeat_text: true,
                allow_typo: true,
                pair: None,
                tag: "mt_pending_fix_date",
            });
        } else {
            let tk = *pick(new_tasks, &mut rng);
            let prev = write(
                schema,
                "task.add",
                [("title", sq(tk)), ("due", "at('today')".to_owned())],
            )?;
            candidates.push(Candidate {
                slice: Slice::S7,
                world_idx: wi,
                anchor: random_anchor(&mut rng),
                hour: 10,
                minute: 0,
                user_text: text,
                prev_ask: Some(format!("add task {tk} due today")),
                prev_stmt: Some(prev),
                prev_results: Vec::new(),
                prev_val: None,
                focus: None,
                pending: Some(format!("Add task \"{tk}\" due today")),
                pending_proposal: Some(Proposal {
                    id: "mt_tk_d".to_owned(),
                    op: "task.add".to_owned(),
                    ready: true,
                    destructive: false,
                    calls: Vec::new(),
                    fields: Vec::new(),
                    missing_slots: Vec::new(),
                    summary_lines: vec![format!("Add task {tk} due today")],
                    editor_route: None,
                    pre_images: BTreeMap::new(),
                }),
                undo: None,
                extra_actions: Vec::new(),
                ocr_lines: Vec::new(),
                image_card: None,
                target_builder: TargetSpec::Fixed(write(
                    schema,
                    "task.add",
                    [("title", sq(tk)), ("due", format!("at('{when_ir}')"))],
                )?),
                allow_repeat_text: true,
                allow_typo: true,
                pair: None,
                tag: "mt_pending_fix_date",
            });
        }
    }

    for _ in 0..rc(170, 14) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let shop = w.spec.cafe_name.as_str();
        let old_val = if w.spec.currency == "INR" { 280 } else { 19 };
        let new_val = if w.spec.currency == "INR" {
            160 + rng.gen_range(950)
        } else {
            11 + rng.gen_range(95)
        };
        let (raw_amt, clean_amt) = amt_text(&w.spec, new_val, &mut rng);
        let text = fill(
            pick_tmpl(bank, "mt_pending_fix_amount", split, &mut rng),
            &[("amt", raw_amt.as_str())],
        );
        let prev = write(
            schema,
            "txn.add",
            [
                ("title", sq(shop)),
                ("amount", old_val.to_string()),
                ("flow", "out".to_owned()),
            ],
        )?;
        candidates.push(Candidate {
            slice: Slice::S7,
            world_idx: wi,
            anchor: random_anchor(&mut rng),
            hour: 11,
            minute: 0,
            user_text: text,
            prev_ask: Some(format!("spent {}{old_val} at {shop}", w.spec.currency_sym)),
            prev_stmt: Some(prev),
            prev_results: Vec::new(),
            prev_val: None,
            focus: None,
            pending: Some(format!(
                "Add expense \"{shop}\" {}{old_val}",
                w.spec.currency_sym
            )),
            pending_proposal: Some(Proposal {
                id: "mt_tx_a".to_owned(),
                op: "txn.add".to_owned(),
                ready: true,
                destructive: false,
                calls: Vec::new(),
                fields: Vec::new(),
                missing_slots: Vec::new(),
                summary_lines: vec![format!(
                    "Add expense {shop} {}{old_val}",
                    w.spec.currency_sym
                )],
                editor_route: None,
                pre_images: BTreeMap::new(),
            }),
            undo: None,
            extra_actions: Vec::new(),
            ocr_lines: Vec::new(),
            image_card: None,
            target_builder: TargetSpec::Fixed(write(
                schema,
                "txn.add",
                [
                    ("title", sq(shop)),
                    ("amount", clean_amt),
                    ("flow", "out".to_owned()),
                ],
            )?),
            allow_repeat_text: true,
            allow_typo: true,
            pair: None,
            tag: "mt_pending_fix_amount",
        });
    }

    for _ in 0..rc(180, 14) {
        let wi = pick_w(&mut rng);
        if rng.gen_range(2) == 0 {
            let old_ev = *pick(new_events, &mut rng);
            let new_ev = *pick(new_events, &mut rng);
            if old_ev == new_ev {
                continue;
            }
            let text = fill(
                pick_tmpl(bank, "mt_pending_fix_title", split, &mut rng),
                &[("new_title", new_ev)],
            );
            let prev = write(
                schema,
                "event.add",
                [
                    ("title", sq(old_ev)),
                    ("starts", "at('tomorrow 10:00')".to_owned()),
                ],
            )?;
            candidates.push(Candidate {
                slice: Slice::S7,
                world_idx: wi,
                anchor: random_anchor(&mut rng),
                hour: 12,
                minute: 0,
                user_text: text,
                prev_ask: Some(format!("schedule {old_ev} tomorrow at 10am")),
                prev_stmt: Some(prev),
                prev_results: Vec::new(),
                prev_val: None,
                focus: None,
                pending: Some(format!("Add event \"{old_ev}\" tomorrow at 10:00 AM")),
                pending_proposal: Some(Proposal {
                    id: "mt_ev_ttl".to_owned(),
                    op: "event.add".to_owned(),
                    ready: true,
                    destructive: false,
                    calls: Vec::new(),
                    fields: Vec::new(),
                    missing_slots: Vec::new(),
                    summary_lines: vec![format!("Add event {old_ev} tomorrow at 10:00")],
                    editor_route: None,
                    pre_images: BTreeMap::new(),
                }),
                undo: None,
                extra_actions: Vec::new(),
                ocr_lines: Vec::new(),
                image_card: None,
                target_builder: TargetSpec::Fixed(write(
                    schema,
                    "event.add",
                    [
                        ("title", sq(new_ev)),
                        ("starts", "at('tomorrow 10:00')".to_owned()),
                    ],
                )?),
                allow_repeat_text: true,
                allow_typo: true,
                pair: None,
                tag: "mt_pending_fix_title",
            });
        } else {
            let old_t = *pick(new_tasks, &mut rng);
            let new_t = *pick(new_tasks, &mut rng);
            if old_t == new_t {
                continue;
            }
            let text = fill(
                pick_tmpl(bank, "mt_pending_fix_title", split, &mut rng),
                &[("new_title", new_t)],
            );
            let prev = write(
                schema,
                "task.add",
                [("title", sq(old_t)), ("due", "at('tomorrow')".to_owned())],
            )?;
            candidates.push(Candidate {
                slice: Slice::S7,
                world_idx: wi,
                anchor: random_anchor(&mut rng),
                hour: 12,
                minute: 0,
                user_text: text,
                prev_ask: Some(format!("add task {old_t} due tomorrow")),
                prev_stmt: Some(prev),
                prev_results: Vec::new(),
                prev_val: None,
                focus: None,
                pending: Some(format!("Add task \"{old_t}\" due tomorrow")),
                pending_proposal: Some(Proposal {
                    id: "mt_tk_ttl".to_owned(),
                    op: "task.add".to_owned(),
                    ready: true,
                    destructive: false,
                    calls: Vec::new(),
                    fields: Vec::new(),
                    missing_slots: Vec::new(),
                    summary_lines: vec![format!("Add task {old_t} due tomorrow")],
                    editor_route: None,
                    pre_images: BTreeMap::new(),
                }),
                undo: None,
                extra_actions: Vec::new(),
                ocr_lines: Vec::new(),
                image_card: None,
                target_builder: TargetSpec::Fixed(write(
                    schema,
                    "task.add",
                    [("title", sq(new_t)), ("due", "at('tomorrow')".to_owned())],
                )?),
                allow_repeat_text: true,
                allow_typo: true,
                pair: None,
                tag: "mt_pending_fix_title",
            });
        }
    }

    for _ in 0..rc(150, 14) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let acct = w.entities.account_ids[rng.gen_range(w.entities.account_ids.len())].clone();
        let shop = w.spec.cafe_name.as_str();
        let val = if w.spec.currency == "INR" { 350 } else { 24 };
        let amt_s = val.to_string();
        let disp_amt = format!("{}{val}", w.spec.currency_sym);
        let text = fill(
            pick_tmpl(bank, "mt_pending_fix_account", split, &mut rng),
            &[("acct", acct.title.as_str())],
        );
        let prev = write(
            schema,
            "txn.add",
            [
                ("title", sq(shop)),
                ("amount", amt_s.clone()),
                ("flow", "out".to_owned()),
            ],
        )?;
        candidates.push(Candidate {
            slice: Slice::S7,
            world_idx: wi,
            anchor: random_anchor(&mut rng),
            hour: 12,
            minute: 30,
            user_text: text,
            prev_ask: Some(format!("log {disp_amt} at {shop}")),
            prev_stmt: Some(prev),
            prev_results: Vec::new(),
            prev_val: None,
            focus: None,
            pending: Some(format!("Add expense \"{shop}\" {disp_amt}")),
            pending_proposal: Some(Proposal {
                id: "mt_tx_ac".to_owned(),
                op: "txn.add".to_owned(),
                ready: true,
                destructive: false,
                calls: Vec::new(),
                fields: Vec::new(),
                missing_slots: Vec::new(),
                summary_lines: vec![format!("Add expense {shop} {disp_amt}")],
                editor_route: None,
                pre_images: BTreeMap::new(),
            }),
            undo: None,
            extra_actions: Vec::new(),
            ocr_lines: Vec::new(),
            image_card: None,
            target_builder: TargetSpec::Do {
                op: "txn.add",
                args: vec![
                    ArgSpec::Raw("title", sq(shop)),
                    ArgSpec::Raw("amount", amt_s),
                    ArgSpec::Raw("flow", "out".to_owned()),
                    ArgSpec::ListRef {
                        field: "account_id",
                        kind: "account",
                        item: acct.clone(),
                        fallback_name: acct.title,
                    },
                ],
            },
            allow_repeat_text: true,
            allow_typo: true,
            pair: None,
            tag: "mt_pending_fix_account",
        });
    }

    for _ in 0..rc(340, 18) {
        let wi = pick_w(&mut rng);
        let (prev_ir, target_ir_when, anchor) = if rng.gen_range(3) == 0 {
            ("this month", "last month", random_anchor(&mut rng))
        } else {
            let p_idx = rng.gen_range(MONTH_NUM_IR.len());
            let (p_num, _, p_canon) = MONTH_NUM_IR[p_idx];
            let (_, _, t_canon) = MONTH_NUM_IR[(p_idx + 11) % 12];
            let anchor_year = if p_num == 12 {
                2026
            } else if rng.gen_range(2) == 0 {
                2025
            } else {
                2026
            };
            let anchor_m = if p_num == 12 { 1 } else { p_num + 1 };
            let day = 2 + rng.gen_range(24) as i8;
            let dt = Date::new(anchor_year, anchor_m as i8, day)
                .unwrap_or_else(|_| Date::constant(2026, 6, 15));
            (p_canon, t_canon, dt)
        };
        let (_, cat_ir) = *pick(CATS, &mut rng);
        let text = pick_tmpl(bank, "mt_prev_month_before", split, &mut rng).to_owned();
        let (prev_stmt, next_stmt, prev_ask) = match rng.gen_range(3) {
            0 => (
                select_where(
                    "sum(amount)",
                    "txn",
                    &format!(
                        "flow = 'out' AND about({}) AND during('{prev_ir}')",
                        sq(cat_ir)
                    ),
                ),
                select_where(
                    "sum(amount)",
                    "txn",
                    &format!(
                        "flow = 'out' AND about({}) AND during('{target_ir_when}')",
                        sq(cat_ir)
                    ),
                ),
                format!("{cat_ir} spending in {prev_ir}"),
            ),
            1 => (
                select_where(
                    "remaining",
                    "budget",
                    &format!("category_id = ref({}) AND during('{prev_ir}')", sq(cat_ir)),
                ),
                select_where(
                    "remaining",
                    "budget",
                    &format!(
                        "category_id = ref({}) AND during('{target_ir_when}')",
                        sq(cat_ir)
                    ),
                ),
                format!("{cat_ir} budget remaining for {prev_ir}"),
            ),
            _ => (
                select_where(
                    "sum(distance_m)",
                    "workout",
                    &format!("during('{prev_ir}')"),
                ),
                select_where(
                    "sum(distance_m)",
                    "workout",
                    &format!("during('{target_ir_when}')"),
                ),
                format!("total workout distance in {prev_ir}"),
            ),
        };
        candidates.push(Candidate {
            slice: Slice::S7,
            world_idx: wi,
            anchor,
            hour: 11,
            minute: 0,
            user_text: text,
            prev_ask: Some(prev_ask),
            prev_stmt: Some(prev_stmt),
            prev_results: Vec::new(),
            prev_val: None,
            focus: None,
            pending: None,
            pending_proposal: None,
            undo: None,
            extra_actions: Vec::new(),
            ocr_lines: Vec::new(),
            image_card: None,
            target_builder: TargetSpec::Fixed(next_stmt),
            allow_repeat_text: true,
            allow_typo: true,
            pair: None,
            tag: "mt_prev_month_before",
        });
    }

    for _ in 0..rc(100, 10) {
        let wi = pick_w(&mut rng);
        let (_, cat_ir) = *pick(CATS, &mut rng);
        let text = pick_tmpl(bank, "mt_prev_difference", split, &mut rng).to_owned();
        let (prev_stmt, q1, q2, prev_ask) = if rng.gen_range(2) == 0 {
            (
                select_where(
                    "sum(amount)",
                    "txn",
                    &format!(
                        "flow = 'out' AND about({}) AND (during('this month') OR during('last month'))",
                        sq(cat_ir)
                    ),
                ),
                select_where(
                    "sum(amount)",
                    "txn",
                    &format!(
                        "flow = 'out' AND about({}) AND during('this month')",
                        sq(cat_ir)
                    ),
                ),
                select_where(
                    "sum(amount)",
                    "txn",
                    &format!(
                        "flow = 'out' AND about({}) AND during('last month')",
                        sq(cat_ir)
                    ),
                ),
                format!("{cat_ir} spending this month vs last month"),
            )
        } else {
            (
                select_where(
                    "sum(distance_m)",
                    "workout",
                    "(during('this month') OR during('last month'))",
                ),
                select_where("sum(distance_m)", "workout", "during('this month')"),
                select_where("sum(distance_m)", "workout", "during('last month')"),
                "workout distance this month vs last month".to_owned(),
            )
        };
        candidates.push(Candidate {
            slice: Slice::S7,
            world_idx: wi,
            anchor: Date::constant(2026, 6, 15),
            hour: 11,
            minute: 30,
            user_text: text,
            prev_ask: Some(prev_ask),
            prev_stmt: Some(prev_stmt),
            prev_results: Vec::new(),
            prev_val: None,
            focus: None,
            pending: None,
            pending_proposal: None,
            undo: None,
            extra_actions: Vec::new(),
            ocr_lines: Vec::new(),
            image_card: None,
            target_builder: TargetSpec::Fixed(format!("$1 = {q1}; $2 = {q2}; EVAL $1 - $2")),
            allow_repeat_text: true,
            allow_typo: true,
            pair: None,
            tag: "mt_prev_difference",
        });
    }

    for _ in 0..rc(340, 18) {
        let wi = pick_w(&mut rng);
        let i1 = rng.gen_range(CATS.len());
        let mut i2 = (i1 + 1 + rng.gen_range(CATS.len() - 1)) % CATS.len();
        if CATS[i1].1 == CATS[i2].1 {
            i2 = (i2 + 1) % CATS.len();
        }
        let (_, old_cat) = CATS[i1];
        let (new_cat_txt, new_cat_ir) = CATS[i2];
        let (_, m_canon) = *pick(MONTHS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "mt_prev_switch_cat", split, &mut rng),
            &[("cat", new_cat_txt)],
        );
        let (prev_stmt, next_stmt, prev_ask) = match rng.gen_range(3) {
            0 => (
                select_where(
                    "sum(amount)",
                    "txn",
                    &format!(
                        "flow = 'out' AND about({}) AND during('{m_canon}')",
                        sq(old_cat)
                    ),
                ),
                select_where(
                    "sum(amount)",
                    "txn",
                    &format!(
                        "flow = 'out' AND about({}) AND during('{m_canon}')",
                        sq(new_cat_ir)
                    ),
                ),
                format!("how much on {old_cat} in {m_canon}"),
            ),
            1 => (
                select_where(
                    "*",
                    "txn",
                    &format!(
                        "flow = 'out' AND about({}) AND during('{m_canon}')",
                        sq(old_cat)
                    ),
                ),
                select_where(
                    "*",
                    "txn",
                    &format!(
                        "flow = 'out' AND about({}) AND during('{m_canon}')",
                        sq(new_cat_ir)
                    ),
                ),
                format!("show {old_cat} purchases in {m_canon}"),
            ),
            _ => (
                select_where(
                    "remaining",
                    "budget",
                    &format!("category_id = ref({}) AND during('{m_canon}')", sq(old_cat)),
                ),
                select_where(
                    "remaining",
                    "budget",
                    &format!(
                        "category_id = ref({}) AND during('{m_canon}')",
                        sq(new_cat_ir)
                    ),
                ),
                format!("{old_cat} budget left for {m_canon}"),
            ),
        };
        candidates.push(Candidate {
            slice: Slice::S7,
            world_idx: wi,
            anchor: random_anchor(&mut rng),
            hour: 13,
            minute: 0,
            user_text: text,
            prev_ask: Some(prev_ask),
            prev_stmt: Some(prev_stmt),
            prev_results: Vec::new(),
            prev_val: None,
            focus: None,
            pending: None,
            pending_proposal: None,
            undo: None,
            extra_actions: Vec::new(),
            ocr_lines: Vec::new(),
            image_card: None,
            target_builder: TargetSpec::Fixed(next_stmt),
            allow_repeat_text: true,
            allow_typo: true,
            pair: None,
            tag: "mt_prev_switch_cat",
        });
    }

    for _ in 0..rc(340, 18) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let people: Vec<_> = w
            .spec
            .people
            .iter()
            .filter(|p| !p.trashed && !p.title.starts_with(&w.spec.twin_first))
            .collect();
        if people.len() < 2 {
            continue;
        }
        let i1 = rng.gen_range(people.len());
        let i2 = (i1 + 1 + rng.gen_range(people.len() - 1)) % people.len();
        let p_old = people[i1];
        let p_new = people[i2];
        let Some(p_new_item) = w.entities.by_key.get(&p_new.key).cloned() else {
            continue;
        };
        let p_surf = if is_train && rng.gen_range(2) == 0 {
            p_new.given.as_str()
        } else {
            p_new.title.as_str()
        };
        let text = fill(
            pick_tmpl(bank, "mt_prev_switch_person", split, &mut rng),
            &[("p", p_surf)],
        );
        let (table, pred_col, prev_stmt, prev_ask) = match rng.gen_range(4) {
            0 => (
                "event",
                "with_person = ref({h})",
                select_where(
                    "*",
                    "event",
                    &format!("with_person = ref({})", sq(&p_old.title)),
                ),
                format!("events with {}", p_old.title),
            ),
            1 => (
                "note",
                "about_person = ref({h})",
                select_where(
                    "*",
                    "note",
                    &format!("about_person = ref({})", sq(&p_old.title)),
                ),
                format!("notes about {}", p_old.title),
            ),
            2 => (
                "task",
                "about_person = ref({h})",
                select_where(
                    "*",
                    "task",
                    &format!("about_person = ref({})", sq(&p_old.title)),
                ),
                format!("tasks about {}", p_old.title),
            ),
            _ => (
                "photo",
                "with_person = ref({h})",
                select_where(
                    "*",
                    "photo",
                    &format!("with_person = ref({})", sq(&p_old.title)),
                ),
                format!("photos with {}", p_old.title),
            ),
        };
        candidates.push(Candidate {
            slice: Slice::S7,
            world_idx: wi,
            anchor: random_anchor(&mut rng),
            hour: 14,
            minute: 0,
            user_text: text,
            prev_ask: Some(prev_ask),
            prev_stmt: Some(prev_stmt),
            prev_results: Vec::new(),
            prev_val: None,
            focus: None,
            pending: None,
            pending_proposal: None,
            undo: None,
            extra_actions: Vec::new(),
            ocr_lines: Vec::new(),
            image_card: None,
            target_builder: TargetSpec::SelectMatch {
                table,
                cols: "*",
                kind: "person",
                item: p_new_item,
                template: pred_col.to_owned(),
                fallback_ref_in_text: Some(p_surf.to_owned()),
            },
            allow_repeat_text: true,
            allow_typo: true,
            pair: None,
            tag: "mt_prev_switch_person",
        });
    }

    for _ in 0..rc(340, 16) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let text = pick_tmpl(bank, "mt_focus_detail_followup", split, &mut rng).to_owned();
        let low = text.to_ascii_lowercase();
        let (fkind, table, ftitle) = if low.contains("who")
            || low.contains("guest")
            || low.contains("coming")
            || low.contains("attend")
            || low.contains("where")
            || low.contains("address")
        {
            let events: Vec<_> = w.spec.events.iter().filter(|e| !e.trashed).collect();
            (
                "event",
                "event",
                events[rng.gen_range(events.len())].title.clone(),
            )
        } else if low.contains("number")
            || low.contains("phone")
            || low.contains("email")
            || low.contains("contact")
            || low.contains("their")
            || low.contains("them")
            || low.contains("call")
        {
            let people: Vec<_> = w
                .spec
                .people
                .iter()
                .filter(|p| !p.trashed && !p.title.starts_with(&w.spec.twin_first))
                .collect();
            (
                "person",
                "person",
                people[rng.gen_range(people.len())].title.clone(),
            )
        } else if low.contains("due")
            || low.contains("deadline")
            || low.contains("priority")
            || low.contains("listed")
        {
            let tasks: Vec<_> = w.spec.tasks.iter().filter(|t| !t.trashed).collect();
            (
                "task",
                "task",
                tasks[rng.gen_range(tasks.len())].title.clone(),
            )
        } else if low.contains("checklist")
            || low.contains("written")
            || low.contains("note")
            || low.contains("attached")
            || low.contains("notebook")
        {
            let notes: Vec<_> = w.spec.notes.iter().filter(|n| !n.trashed).collect();
            (
                "note",
                "note",
                notes[rng.gen_range(notes.len())].title.clone(),
            )
        } else if low.contains("folder")
            || low.contains("policy")
            || low.contains("expir")
            || low.contains("clause")
            || low.contains("file")
        {
            let docs: Vec<_> = w.spec.docs.iter().filter(|d| !d.trashed).collect();
            (
                "document",
                "document",
                docs[rng.gen_range(docs.len())].title.clone(),
            )
        } else if low.contains("album") || low.contains("photo") || low.contains("picture") {
            (
                "photo",
                "photo",
                w.entities.photo_ids[rng.gen_range(w.entities.photo_ids.len())]
                    .title
                    .clone(),
            )
        } else {
            let events: Vec<_> = w.spec.events.iter().filter(|e| !e.trashed).collect();
            (
                "event",
                "event",
                events[rng.gen_range(events.len())].title.clone(),
            )
        };
        candidates.push(Candidate {
            slice: Slice::S7,
            world_idx: wi,
            anchor: random_anchor(&mut rng),
            hour: 15,
            minute: 0,
            user_text: text,
            prev_ask: None,
            prev_stmt: None,
            prev_results: Vec::new(),
            prev_val: None,
            focus: Some((fkind.to_owned(), ftitle)),
            pending: None,
            pending_proposal: None,
            undo: None,
            extra_actions: Vec::new(),
            ocr_lines: Vec::new(),
            image_card: None,
            target_builder: TargetSpec::Fixed(select_where("*", table, "ref(it)")),
            allow_repeat_text: true,
            allow_typo: true,
            pair: None,
            tag: "followup_focus_mt",
        });
    }

    let push_with_ctx = |out: &mut Vec<Candidate>,
                         rng: &mut SeededRng,
                         slice: Slice,
                         wi: usize,
                         text: String,
                         prev_ask: Option<String>,
                         prev_stmt: Option<String>,
                         prev_results: Vec<VaultMatch>,
                         prev_val: Option<String>,
                         target: TargetSpec,
                         allow_repeat_text: bool,
                         allow_typo: bool,
                         tag: &'static str| {
        out.push(Candidate {
            prev_ask,
            prev_stmt,
            prev_results,
            prev_val,
            allow_repeat_text,
            allow_typo,
            pair: None,
            ..sample(rng, slice, wi, text, target, tag)
        });
    };

    for _ in 0..rc(95, 8) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let acct = w.entities.account_ids[rng.gen_range(w.entities.account_ids.len())].clone();
        let tmpl = pick_tmpl(bank, "account_edit_on_budget", split, &mut rng);
        let low = tmpl.to_ascii_lowercase();
        let off_budget = [
            "off-budget",
            "off my budget",
            "exclude",
            "skip ",
            "leave ",
            "stop ",
            "taking ",
            "take ",
            "shouldn't count",
            "ignore ",
            "outside ",
            "remove ",
        ]
        .iter()
        .any(|k| low.contains(k));
        let text = fill(tmpl, &[("acct", acct.title.as_str())]);
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "account.edit",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "account",
                        item: acct.clone(),
                        fallback_name: Some(acct.title),
                    },
                    ArgSpec::Raw(
                        "on_budget",
                        if off_budget { "false" } else { "true" }.to_owned(),
                    ),
                ],
            },
            "account_edit_on_budget",
        );
    }

    for _ in 0..rc(180, 14) {
        let wi = pick_w(&mut rng);
        let text = pick_tmpl(bank, "chat_trivia_offline_boundary", split, &mut rng).to_owned();
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S8,
            wi,
            text,
            TargetSpec::Fixed("CHAT()".to_owned()),
            false,
            "chat_trivia_offline_boundary",
        );
    }

    for _ in 0..rc(110, 9) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let shop = *pick(
            &[
                w.spec.cafe_name.as_str(),
                w.spec.grocery_shop.as_str(),
                w.spec.freq_shop.as_str(),
                w.spec.pharmacy_shop.as_str(),
                w.spec.fuel_shop.as_str(),
            ],
            &mut rng,
        );
        let text = fill(
            pick_tmpl(bank, "clarify_money_missing_amount", split, &mut rng),
            &[("shop", shop)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S8,
            wi,
            text,
            TargetSpec::Fixed("CLARIFY()".to_owned()),
            "clarify_money_missing_amount",
        );
    }

    for _ in 0..rc(110, 9) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let base_val = if w.spec.currency == "INR" {
            150 + rng.gen_range(2200)
        } else {
            10 + rng.gen_range(140)
        };
        let (raw_amt, _) = amt_text(&w.spec, base_val, &mut rng);
        let text = fill(
            pick_tmpl(bank, "clarify_money_missing_target", split, &mut rng),
            &[("amt", raw_amt.as_str())],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S8,
            wi,
            text,
            TargetSpec::Fixed("CLARIFY()".to_owned()),
            "clarify_money_missing_target",
        );
    }

    for _ in 0..rc(120, 10) {
        let wi = pick_w(&mut rng);
        let text = pick_tmpl(bank, "clarify_money_unsupported", split, &mut rng).to_owned();
        push_rep(
            &mut candidates,
            &mut rng,
            Slice::S8,
            wi,
            text,
            TargetSpec::Fixed("CLARIFY()".to_owned()),
            false,
            "clarify_money_unsupported",
        );
    }

    for _ in 0..rc(70, 6) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        if w.entities.split_txns.is_empty() {
            continue;
        }
        let sp = w.entities.split_txns[rng.gen_range(w.entities.split_txns.len())].clone();
        let amt1_s = format!("{}{}", w.spec.currency_sym, sp.amt1);
        let amt2_s = format!("{}{}", w.spec.currency_sym, sp.amt2);
        let text = fill(
            pick_tmpl(bank, "contrast_txn_split_vs_add_split", split, &mut rng),
            &[
                ("shop", &sp.item.title),
                ("amt1", &amt1_s),
                ("cat1", &sp.cat1_title),
                ("amt2", &amt2_s),
                ("cat2", &sp.cat2_title),
            ],
        );
        let splits = sp.splits();
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "txn.split",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "txn",
                        item: sp.item.clone(),
                        fallback_name: Some(sp.item.title),
                    },
                    ArgSpec::Raw("splits", splits),
                ],
            },
            "contrast_txn_split_vs_add_split",
        );
    }

    for _ in 0..rc(70, 6) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let shop = *pick(
            &[
                w.spec.cafe_name.as_str(),
                w.spec.grocery_shop.as_str(),
                w.spec.freq_shop.as_str(),
                w.spec.pharmacy_shop.as_str(),
            ],
            &mut rng,
        );
        let base_val = if w.spec.currency == "INR" {
            180 + rng.gen_range(1600)
        } else {
            12 + rng.gen_range(95)
        };
        let (raw_amt, clean_amt) = amt_text(&w.spec, base_val, &mut rng);
        let text = fill(
            pick_tmpl(bank, "contrast_txn_split_vs_add_new", split, &mut rng),
            &[("shop", shop), ("amt", raw_amt.as_str())],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "txn.add",
                args: vec![
                    ArgSpec::Raw("title", sq(shop)),
                    ArgSpec::Raw("amount", clean_amt),
                    ArgSpec::Raw("flow", "out".to_owned()),
                ],
            },
            "contrast_txn_split_vs_add_new",
        );
    }

    for _ in 0..rc(55, 5) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let events: Vec<_> = w
            .spec
            .events
            .iter()
            .filter(|e| !e.trashed && !e.cancelled)
            .collect();
        if events.is_empty() {
            continue;
        }
        let ev = events[rng.gen_range(events.len())];
        let Some(ev_item) = w.entities.by_key.get(&ev.key).cloned() else {
            continue;
        };
        let (when_txt, when_ir) = *pick(WRITE_TIMED_WHENS, &mut rng);
        let (tm_txt, tm_ir) = *pick(TIMES, &mut rng);
        let t = *pick(new_tasks, &mut rng);
        let text = fill(
            pick_tmpl(bank, "multi_event_edit_task_add", split, &mut rng),
            &[
                ("ev", ev.title.as_str()),
                ("when", when_txt),
                ("time", tm_txt),
                ("t", t),
            ],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::MultiDo(vec![
                StepSpec {
                    op: "event.edit",
                    args: vec![
                        ArgSpec::EntityRef {
                            field: "id",
                            kind: "event",
                            item: ev_item,
                            fallback_name: Some(ev.title.clone()),
                        },
                        ArgSpec::Raw("starts", format!("at('{when_ir} {tm_ir}')")),
                    ],
                },
                StepSpec {
                    op: "task.add",
                    args: vec![ArgSpec::Raw("title", sq(t))],
                },
            ]),
            "multi_event_edit_task_add",
        );
    }

    for _ in 0..rc(55, 5) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let tasks: Vec<_> = w
            .spec
            .tasks
            .iter()
            .filter(|t| !t.done && !t.trashed)
            .collect();
        let lists: Vec<_> = w
            .spec
            .notes
            .iter()
            .filter(|n| !n.trashed && !n.checklist_items.is_empty())
            .collect();
        if tasks.is_empty() || lists.is_empty() {
            continue;
        }
        let tk = tasks[rng.gen_range(tasks.len())];
        let nt = lists[rng.gen_range(lists.len())];
        let (Some(tk_item), Some(nt_item)) = (
            w.entities.by_key.get(&tk.key).cloned(),
            w.entities.by_key.get(&nt.key).cloned(),
        ) else {
            continue;
        };
        let new_it = *pick(NEW_ITEMS, &mut rng);
        let text = fix_list_list(fill(
            pick_tmpl(bank, "multi_task_complete_note_append", split, &mut rng),
            &[
                ("t", tk.title.as_str()),
                ("item", new_it),
                ("nt", nt.title.as_str()),
            ],
        ));
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::MultiDo(vec![
                StepSpec {
                    op: "task.complete",
                    args: vec![ArgSpec::EntityRef {
                        field: "id",
                        kind: "task",
                        item: tk_item,
                        fallback_name: Some(tk.title.clone()),
                    }],
                },
                StepSpec {
                    op: "note.append",
                    args: vec![
                        ArgSpec::EntityRef {
                            field: "id",
                            kind: "note",
                            item: nt_item,
                            fallback_name: Some(nt.title.clone()),
                        },
                        ArgSpec::Raw("items", writes::items([new_it])),
                    ],
                },
            ]),
            "multi_task_complete_note_append",
        );
    }

    for _ in 0..rc(55, 5) {
        let wi = pick_w(&mut rng);
        let (name, _, _) = *pick(new_people, &mut rng);
        let ev = *pick(new_events, &mut rng);
        let (when_txt, when_ir) = *pick(WRITE_TIMED_WHENS, &mut rng);
        let (tm_txt, tm_ir) = *pick(TIMES, &mut rng);
        let text = fill(
            pick_tmpl(bank, "multi_person_add_event_propose", split, &mut rng),
            &[
                ("p", name),
                ("ev", ev),
                ("when", when_txt),
                ("time", tm_txt),
            ],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::MultiDo(vec![
                StepSpec {
                    op: "person.add",
                    args: vec![ArgSpec::Raw("title", sq(name))],
                },
                StepSpec {
                    op: "event.add",
                    args: vec![
                        ArgSpec::Raw("title", sq(ev)),
                        ArgSpec::Raw("starts", format!("at('{when_ir} {tm_ir}')")),
                    ],
                },
            ]),
            "multi_person_add_event_propose",
        );
    }

    for _ in 0..rc(55, 5) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        if w.entities.unique_txn_ids.is_empty() {
            continue;
        }
        let tx = w.entities.unique_txn_ids[rng.gen_range(w.entities.unique_txn_ids.len())].clone();
        let (cat_txt, cat_ir) = *pick(CATS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "multi_txn_cat_flag_star", split, &mut rng),
            &[("shop", tx.title.as_str()), ("cat", cat_txt)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::MultiDo(vec![
                StepSpec {
                    op: "txn.categorize",
                    args: vec![
                        ArgSpec::EntityRef {
                            field: "ids",
                            kind: "txn",
                            item: tx.clone(),
                            fallback_name: Some(tx.title.clone()),
                        },
                        ArgSpec::Raw("category_id", format!("ref({})", sq(cat_ir))),
                    ],
                },
                StepSpec {
                    op: "flag.set/starred",
                    args: vec![ArgSpec::EntityRef {
                        field: "id",
                        kind: "txn",
                        item: tx.clone(),
                        fallback_name: Some(tx.title),
                    }],
                },
            ]),
            "multi_txn_cat_flag_star",
        );
    }

    for _ in 0..rc(70, 6) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let acct = w.entities.account_ids[rng.gen_range(w.entities.account_ids.len())].clone();
        let base_val = if w.spec.currency == "INR" {
            (5 + rng.gen_range(90)) * 500
        } else {
            (5 + rng.gen_range(60)) * 50
        };
        let (raw_amt, clean_amt) = amt_text(&w.spec, base_val, &mut rng);
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let day = 1 + rng.gen_range(28);
        let (date_disp, date_ir) = month_day_surface(m_disp, m_canon, day, &mut rng);
        let tmpl = pick_tmpl(bank, "account_set_opening", split, &mut rng);
        let low = tmpl.to_ascii_lowercase();
        let owed = low.contains("owed") || low.contains("owing") || low.contains("debt");
        let text = fill(
            tmpl,
            &[
                ("acct", acct.title.as_str()),
                ("amt", raw_amt.as_str()),
                ("date", date_disp.as_str()),
            ],
        );
        let mut args = vec![
            ArgSpec::EntityRef {
                field: "id",
                kind: "account",
                item: acct.clone(),
                fallback_name: Some(acct.title),
            },
            ArgSpec::Raw("opening", clean_amt),
        ];
        if tmpl.contains("{date}") {
            args.push(ArgSpec::Raw("opening_on", format!("at('{date_ir}')")));
        }
        if owed {
            args.push(ArgSpec::Raw("opening_owed", "true".to_owned()));
        }
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "account.edit",
                args,
            },
            "account_edit_opening",
        );
    }

    for _ in 0..rc(70, 6) {
        let wi = pick_w(&mut rng);
        let seeded_cats: Vec<(&str, &str)> = CATS
            .iter()
            .copied()
            .filter(|(_, ir)| {
                let target = ir.to_ascii_lowercase();
                worlds[wi].spec.budgets.iter().any(|b| {
                    let tail = b.category.rsplit([':', '.']).next().unwrap_or("");
                    tail == target
                })
            })
            .collect();
        let (cat_txt, cat_ir) = if seeded_cats.is_empty() {
            *pick(CATS, &mut rng)
        } else {
            *pick(&seeded_cats, &mut rng)
        };
        const SEEDED_BUDGET_MONTHS: &[(&str, &str)] = &[
            ("January", "january"),
            ("February", "february"),
            ("May", "may"),
            ("June", "june"),
            ("November", "november"),
            ("December", "december"),
        ];
        let (m_disp, m_canon) = *pick(SEEDED_BUDGET_MONTHS, &mut rng);
        let tmpl = pick_tmpl(bank, "budget_carry_toggle", split, &mut rng);
        let low = tmpl.to_ascii_lowercase();
        let carry_off = [
            "off",
            "no rollover",
            "disabl",
            "stop ",
            "clear ",
            "deactivate",
        ]
        .iter()
        .any(|k| low.contains(k));
        let text = fill(tmpl, &[("cat", cat_txt), ("month", m_disp)]);
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "budget.set",
                args: vec![
                    ArgSpec::Raw("category_id", format!("ref({})", sq(cat_ir))),
                    ArgSpec::Raw("month", format!("at('{m_canon}')")),
                    ArgSpec::Raw("carry", if carry_off { "false" } else { "true" }.to_owned()),
                ],
            },
            "budget_carry_toggle",
        );
        if let Some(last) = candidates.last_mut() {
            last.anchor = Date::constant(2026, 6, 15);
        }
    }

    for _ in 0..rc(70, 6) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let acct = w.entities.account_ids[rng.gen_range(w.entities.account_ids.len())].clone();
        let base_val = if w.spec.currency == "INR" {
            (4 + rng.gen_range(80)) * 500
        } else {
            (4 + rng.gen_range(50)) * 50
        };
        let (raw_amt, clean_amt) = amt_text(&w.spec, base_val, &mut rng);
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let day = 1 + rng.gen_range(28);
        let (date_disp, date_ir) = month_day_surface(m_disp, m_canon, day, &mut rng);
        let tmpl = pick_tmpl(bank, "checkpoint_record", split, &mut rng);
        let text = fill(
            tmpl,
            &[
                ("acct", acct.title.as_str()),
                ("amt", raw_amt.as_str()),
                ("when", date_disp.as_str()),
            ],
        );
        let mut args = vec![
            ArgSpec::EntityRef {
                field: "account_id",
                kind: "account",
                item: acct.clone(),
                fallback_name: Some(acct.title),
            },
            ArgSpec::Raw("balance", clean_amt),
        ];
        if tmpl.contains("{when}") {
            args.push(ArgSpec::Raw("day", format!("at('{date_ir}')")));
        }
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "checkpoint.add",
                args,
            },
            "checkpoint.add",
        );
    }

    for _ in 0..rc(70, 6) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let pattern = *pick(
            &[
                w.spec.cafe_name.as_str(),
                w.spec.grocery_shop.as_str(),
                w.spec.fuel_shop.as_str(),
                w.spec.transit_shop.as_str(),
                w.spec.utility_shop.as_str(),
                w.spec.pharmacy_shop.as_str(),
            ],
            &mut rng,
        );
        let (cat_txt, cat_ir) = *pick(CATS, &mut rng);
        let acct = w.entities.account_ids[rng.gen_range(w.entities.account_ids.len())].clone();
        let tmpl = pick_tmpl(bank, "rule_add", split, &mut rng);
        let low = tmpl.to_ascii_lowercase().replace("{pattern}", "");
        let match_mode = if low.contains("exact") {
            "is"
        } else if low.contains("regex") || low.contains("pattern") {
            "matches"
        } else {
            "contains"
        };
        let text = fill(
            tmpl,
            &[
                ("pattern", pattern),
                ("cat", cat_txt),
                ("acct", acct.title.as_str()),
            ],
        );
        let mut args = vec![
            ArgSpec::Raw("match_mode", match_mode.to_owned()),
            ArgSpec::Raw("match_text", sq(pattern)),
            ArgSpec::Raw("category_id", format!("ref({})", sq(cat_ir))),
        ];
        if tmpl.contains("{acct}") {
            args.push(ArgSpec::EntityRef {
                field: "account_id",
                kind: "account",
                item: acct.clone(),
                fallback_name: Some(acct.title),
            });
        }
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "rule.add",
                args,
            },
            "rule.add",
        );
    }

    for _ in 0..rc(70, 6) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        if w.entities.rule_ids.is_empty() {
            continue;
        }
        let rule = w.entities.rule_ids[rng.gen_range(w.entities.rule_ids.len())].clone();
        let (cat_txt, cat_ir) = *pick(CATS, &mut rng);
        let tmpl = pick_tmpl(bank, "rule_edit", split, &mut rng);
        let text = fill(tmpl, &[("rule", rule.title.as_str()), ("cat", cat_txt)]);
        let mut args = vec![ArgSpec::EntityRef {
            field: "id",
            kind: "rule",
            item: rule.clone(),
            fallback_name: Some(rule.title),
        }];
        if tmpl.contains("{cat}") {
            args.push(ArgSpec::Raw("category_id", format!("ref({})", sq(cat_ir))));
        } else {
            let low = tmpl.to_ascii_lowercase();
            let disable = !low.contains("back on")
                && ["disable", "pause", "turn off", "off ", "deactivate", "mute"]
                    .iter()
                    .any(|k| low.contains(k));
            args.push(ArgSpec::Raw(
                "enabled",
                if disable { "false" } else { "true" }.to_owned(),
            ));
        }
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "rule.edit",
                args,
            },
            "rule.edit",
        );
    }

    for _ in 0..rc(70, 6) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        if w.entities.rule_ids.is_empty() {
            continue;
        }
        let rule = w.entities.rule_ids[rng.gen_range(w.entities.rule_ids.len())].clone();
        let text = fill(
            pick_tmpl(bank, "rule_delete", split, &mut rng),
            &[("rule", rule.title.as_str())],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "rule.delete",
                args: vec![ArgSpec::EntityRef {
                    field: "id",
                    kind: "rule",
                    item: rule.clone(),
                    fallback_name: Some(rule.title),
                }],
            },
            "rule.delete",
        );
    }

    for _ in 0..rc(70, 6) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        if w.entities.linked_transfers.is_empty() {
            continue;
        }
        let xfer =
            w.entities.linked_transfers[rng.gen_range(w.entities.linked_transfers.len())].clone();
        let text = fill(
            pick_tmpl(bank, "txn_unlink_transfer", split, &mut rng),
            &[("xfer", xfer.title.as_str())],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "txn.unlink_transfer",
                args: vec![ArgSpec::EntityRef {
                    field: "id",
                    kind: "txn",
                    item: xfer.clone(),
                    fallback_name: Some(xfer.title),
                }],
            },
            "txn.unlink_transfer",
        );
    }

    for _ in 0..rc(70, 6) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let live_photos: Vec<(ResolvedItem, usize)> = w
            .spec
            .photos
            .iter()
            .enumerate()
            .filter_map(|(i, p)| {
                if p.trashed {
                    return None;
                }
                let aidx = p.album_idx?;
                let item = w.entities.photo_ids.get(i)?.clone();
                Some((item, aidx))
            })
            .collect();
        if w.entities.album_ids.is_empty() || live_photos.is_empty() {
            continue;
        }
        let (ph, aidx) = live_photos[rng.gen_range(live_photos.len())].clone();
        let alb = w.entities.album_ids[aidx % w.entities.album_ids.len()].clone();
        let text = fill(
            pick_tmpl(bank, "album_set_cover", split, &mut rng),
            &[("album", alb.title.as_str()), ("photo", ph.title.as_str())],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "album.set_cover",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "album",
                        item: alb.clone(),
                        fallback_name: Some(alb.title),
                    },
                    ArgSpec::EntityRef {
                        field: "photo_id",
                        kind: "photo",
                        item: ph.clone(),
                        fallback_name: Some(ph.title),
                    },
                ],
            },
            "album.set_cover",
        );
    }

    for _ in 0..rc(70, 6) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let mut trashed: Vec<(&'static str, ResolvedItem)> = Vec::new();
        for t in w.spec.tasks.iter().filter(|t| t.trashed) {
            if let Some(it) = w.entities.by_key.get(&t.key) {
                trashed.push(("task", it.clone()));
            }
        }
        for n in w.spec.notes.iter().filter(|n| n.trashed) {
            if let Some(it) = w.entities.by_key.get(&n.key) {
                trashed.push(("note", it.clone()));
            }
        }
        for d in w.spec.docs.iter().filter(|d| d.trashed) {
            if let Some(it) = w.entities.by_key.get(&d.key) {
                trashed.push(("document", it.clone()));
            }
        }
        for e in w.spec.events.iter().filter(|e| e.trashed) {
            if let Some(it) = w.entities.by_key.get(&e.key) {
                trashed.push(("event", it.clone()));
            }
        }
        for p in w.spec.people.iter().filter(|p| p.trashed) {
            if let Some(it) = w.entities.by_key.get(&p.key) {
                trashed.push(("person", it.clone()));
            }
        }
        for (pidx, ph) in w.spec.photos.iter().enumerate() {
            if ph.trashed
                && let Some(it) = w.entities.photo_ids.get(pidx)
            {
                trashed.push(("photo", it.clone()));
            }
        }
        if trashed.is_empty() {
            continue;
        }
        let (kind, item) = trashed[rng.gen_range(trashed.len())].clone();
        let text = fill(
            pick_tmpl(bank, "entity_purge", split, &mut rng),
            &[("item_ref", item.title.as_str())],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "entity.purge",
                args: vec![ArgSpec::EntityRef {
                    field: "id",
                    kind,
                    item: item.clone(),
                    fallback_name: Some(item.title),
                }],
            },
            "entity.purge",
        );
    }

    for _ in 0..rc(70, 6) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let events: Vec<_> = w
            .spec
            .events
            .iter()
            .filter(|e| !e.trashed && !e.cancelled && e.guest_key.is_some())
            .collect();
        if events.is_empty() {
            continue;
        }
        let ev = events[rng.gen_range(events.len())];
        let Some(gkey) = ev.guest_key.as_deref() else {
            continue;
        };
        let (Some(ev_item), Some(p_item)) = (
            w.entities.by_key.get(&ev.key).cloned(),
            w.entities.by_key.get(gkey).cloned(),
        ) else {
            continue;
        };
        let tmpl = pick_tmpl(bank, "event_respond", split, &mut rng);
        let low = tmpl.to_ascii_lowercase();
        let status = if low.contains("decline")
            || low.contains("rsvp no")
            || low.contains("can't ")
            || low.contains("turn down")
        {
            "declined"
        } else if low.contains("tentative") || low.contains("maybe") || low.contains("not sure") {
            "tentative"
        } else {
            "accepted"
        };
        let text = fill(
            tmpl,
            &[("ev", ev.title.as_str()), ("p", p_item.title.as_str())],
        );
        let mut args = vec![
            ArgSpec::EntityRef {
                field: "id",
                kind: "event",
                item: ev_item,
                fallback_name: Some(ev.title.clone()),
            },
            ArgSpec::Raw("status", status.to_owned()),
        ];
        if tmpl.contains("{p}") {
            args.push(ArgSpec::EntityRef {
                field: "person_id",
                kind: "person",
                item: p_item.clone(),
                fallback_name: Some(p_item.title),
            });
        }
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "event.respond",
                args,
            },
            "event.respond",
        );
    }

    for _ in 0..rc(70, 6) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        if w.entities.place_ids.len() < 2 {
            continue;
        }
        let i1 = rng.gen_range(w.entities.place_ids.len());
        let i2 =
            (i1 + 1 + rng.gen_range(w.entities.place_ids.len() - 1)) % w.entities.place_ids.len();
        let p_from = w.entities.place_ids[i1].clone();
        let p_into = w.entities.place_ids[i2].clone();
        let text = fill(
            pick_tmpl(bank, "place_merge", split, &mut rng),
            &[
                ("from", p_from.title.as_str()),
                ("into", p_into.title.as_str()),
            ],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "place.merge",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "from",
                        kind: "place",
                        item: p_from.clone(),
                        fallback_name: Some(p_from.title),
                    },
                    ArgSpec::EntityRef {
                        field: "into",
                        kind: "place",
                        item: p_into.clone(),
                        fallback_name: Some(p_into.title),
                    },
                ],
            },
            "place.merge",
        );
    }

    const SEEDED_DAILY: &[&str] = &[
        "steps",
        "sleep_min",
        "active_energy_kcal",
        "exercise_min",
        "resting_hr_bpm",
    ];
    let clear_metrics: Vec<_> = metric_words
        .iter()
        .copied()
        .filter(|(_, key)| SEEDED_DAILY.contains(key))
        .collect();
    for _ in 0..rc(70, 6) {
        let wi = pick_w(&mut rng);
        let (m_word, m_key) = *pick(&clear_metrics, &mut rng);
        let (when_txt, when_ir, anchor) = match rng.gen_range(4) {
            0 => {
                let d = 18 + rng.gen_range(13) as i8;
                (
                    "today".to_owned(),
                    "today".to_owned(),
                    Date::new(2026, 12, d).unwrap_or_else(|_| Date::constant(2026, 12, 22)),
                )
            }
            1 => {
                let d = 19 + rng.gen_range(12) as i8;
                (
                    "yesterday".to_owned(),
                    "yesterday".to_owned(),
                    Date::new(2026, 12, d).unwrap_or_else(|_| Date::constant(2026, 12, 22)),
                )
            }
            2 => {
                let day_n = 1 + rng.gen_range(15);
                let (md_disp, md_ir) = month_day_surface("June", "june", day_n, &mut rng);
                (md_disp, md_ir, Date::constant(2026, 6, 15))
            }
            _ => {
                let day_n = 18 + rng.gen_range(11);
                let (md_disp, md_ir) = month_day_surface("December", "december", day_n, &mut rng);
                (md_disp, md_ir, Date::constant(2026, 12, 28))
            }
        };
        let tmpl = pick_tmpl(bank, "measurement_clear", split, &mut rng);
        let text = fill(tmpl, &[("metric", m_word), ("when", &when_txt)]);
        let mut args = vec![ArgSpec::Raw("metric", m_key.to_owned())];
        if tmpl.contains("{when}") {
            args.push(ArgSpec::Raw("day", format!("at('{when_ir}')")));
        }
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "measurement.clear",
                args,
            },
            "measurement.clear",
        );
        if let Some(last) = candidates.last_mut() {
            last.anchor = anchor;
        }
    }

    let baseline_cand_end = candidates.len();

    let met_places: &[&str] = &[
        "at the climbing gym",
        "at the pottery workshop",
        "through Maya at dinner",
        "at the running club",
        "at the bookshop talk",
        "on the Lisbon train",
        "at the neighbourhood cafe",
        "at the design meetup",
        "at the sailing dock",
        "at the school pickup",
    ];

    for (fam, into_first, tag, cnt_tr, cnt_ev) in [
        (
            "person_merge_from_first",
            false,
            "person_merge_from_first",
            45,
            5,
        ),
        (
            "person_merge_into_first",
            true,
            "person_merge_into_first",
            100,
            9,
        ),
    ] {
        for _ in 0..rc(cnt_tr, cnt_ev) {
            let wi = pick_w(&mut rng);
            let w = &worlds[wi];
            let people: Vec<_> = w
                .spec
                .people
                .iter()
                .filter(|p| !p.trashed && !p.title.starts_with(&w.spec.twin_first))
                .collect();
            if people.len() < 2 {
                continue;
            }
            let i1 = rng.gen_range(people.len());
            let i2 = (i1 + 1 + rng.gen_range(people.len() - 1)) % people.len();
            let p_from = people[i1];
            let p_into = people[i2];
            let (Some(it_from), Some(it_into)) = (
                w.entities.by_key.get(&p_from.key).cloned(),
                w.entities.by_key.get(&p_into.key).cloned(),
            ) else {
                continue;
            };
            let tmpl = pick_tmpl(bank, fam, split, &mut rng);
            let text = if into_first {
                fill(
                    tmpl,
                    &[
                        ("into", p_into.title.as_str()),
                        ("from", p_from.title.as_str()),
                    ],
                )
            } else {
                fill(
                    tmpl,
                    &[
                        ("from", p_from.title.as_str()),
                        ("into", p_into.title.as_str()),
                    ],
                )
            };
            push_with_ctx(
                &mut candidates,
                &mut rng,
                Slice::S4,
                wi,
                text,
                None,
                None,
                Vec::new(),
                None,
                TargetSpec::Do {
                    op: "person.merge",
                    args: vec![
                        ArgSpec::EntityRef {
                            field: "from",
                            kind: "person",
                            item: it_from,
                            fallback_name: Some(p_from.title.clone()),
                        },
                        ArgSpec::EntityRef {
                            field: "into",
                            kind: "person",
                            item: it_into,
                            fallback_name: Some(p_into.title.clone()),
                        },
                    ],
                },
                false,
                true,
                tag,
            );
        }
    }

    for _ in 0..rc(70, 6) {
        let wi = pick_w(&mut rng);
        let (name, _, _) = *pick(new_people, &mut rng);
        let role = *pick(ROLES, &mut rng);
        let org = *pick(ORGS, &mut rng);
        let met = *pick(met_places, &mut rng);
        let tmpl = pick_tmpl(bank, "person_add_rich", split, &mut rng);
        let text = fill(
            tmpl,
            &[("p", name), ("role", role), ("org", org), ("met", met)],
        );
        let mut args = vec![ArgSpec::Raw("title", sq(name))];
        if tmpl.contains("{role}") {
            args.push(ArgSpec::Raw("role", sq(role)));
        }
        if tmpl.contains("{org}") {
            args.push(ArgSpec::Raw("org", sq(org)));
        }
        if tmpl.contains("{met}") {
            args.push(ArgSpec::Raw("met", sq(met)));
        }
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::Do {
                op: "person.add",
                args,
            },
            "person_add_rich",
        );
    }

    for _ in 0..rc(45, 4) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let people: Vec<_> = w
            .spec
            .people
            .iter()
            .filter(|p| !p.trashed && !p.title.starts_with(&w.spec.twin_first))
            .collect();
        if people.is_empty() {
            continue;
        }
        let p = people[rng.gen_range(people.len())];
        let Some(p_item) = w.entities.by_key.get(&p.key).cloned() else {
            continue;
        };
        let t = *pick(new_tasks, &mut rng);
        let (when_txt, when_ir) = *pick(REL_WHENS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "multi_touch_and_task", split, &mut rng),
            &[("p", p.title.as_str()), ("t", t), ("when", when_txt)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::MultiDo(vec![
                StepSpec {
                    op: "touch.add",
                    args: vec![
                        ArgSpec::EntityRef {
                            field: "people",
                            kind: "person",
                            item: p_item,
                            fallback_name: Some(p.title.clone()),
                        },
                        ArgSpec::Raw("kind", sq("call")),
                        ArgSpec::Raw("starts", "at('today')".to_owned()),
                    ],
                },
                StepSpec {
                    op: "task.add",
                    args: vec![
                        ArgSpec::Raw("title", sq(t)),
                        ArgSpec::Raw("due", format!("at('{when_ir}')")),
                    ],
                },
            ]),
            "multi_touch_and_task",
        );
    }

    for _ in 0..rc(45, 4) {
        let wi = pick_w(&mut rng);
        let (title, body) = *pick(new_notes, &mut rng);
        let ev = *pick(new_events, &mut rng);
        let (when_txt, when_ir) = *pick(REL_TIMED_WHENS, &mut rng);
        let (tm_txt, tm_ir) = *pick(TIMES, &mut rng);
        let text = fill(
            pick_tmpl(bank, "multi_note_and_event", split, &mut rng),
            &[
                ("title", title),
                ("note_body", body),
                ("ev", ev),
                ("when", when_txt),
                ("time", tm_txt),
            ],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::MultiDo(vec![
                StepSpec {
                    op: "note.add",
                    args: vec![
                        ArgSpec::Raw("title", sq(title)),
                        ArgSpec::Raw("body", sq(body)),
                    ],
                },
                StepSpec {
                    op: "event.add",
                    args: vec![
                        ArgSpec::Raw("title", sq(ev)),
                        ArgSpec::Raw("starts", format!("at('{when_ir} {tm_ir}')")),
                    ],
                },
            ]),
            "multi_note_and_event",
        );
    }

    for _ in 0..rc(45, 4) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let open_tasks: Vec<_> = w
            .spec
            .tasks
            .iter()
            .filter(|t| !t.done && !t.trashed)
            .collect();
        if open_tasks.is_empty() {
            continue;
        }
        let tk = open_tasks[rng.gen_range(open_tasks.len())];
        let Some(tk_item) = w.entities.by_key.get(&tk.key).cloned() else {
            continue;
        };
        let new_t = *pick(new_tasks, &mut rng);
        let (when_txt, when_ir) = *pick(REL_WHENS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "multi_task_complete_and_add", split, &mut rng),
            &[
                ("done_t", tk.title.as_str()),
                ("new_t", new_t),
                ("when", when_txt),
            ],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::MultiDo(vec![
                StepSpec {
                    op: "task.complete",
                    args: vec![ArgSpec::EntityRef {
                        field: "id",
                        kind: "task",
                        item: tk_item,
                        fallback_name: Some(tk.title.clone()),
                    }],
                },
                StepSpec {
                    op: "task.add",
                    args: vec![
                        ArgSpec::Raw("title", sq(new_t)),
                        ArgSpec::Raw("due", format!("at('{when_ir}')")),
                    ],
                },
            ]),
            "multi_task_complete_and_add",
        );
    }

    for _ in 0..rc(45, 4) {
        let wi = pick_w(&mut rng);
        let (wtype, label) = *pick(
            &[
                ("run", "Run"),
                ("walk", "Walk"),
                ("ride", "Ride"),
                ("swim", "Swim"),
                ("hike", "Hike"),
            ],
            &mut rng,
        );
        let dist_km = 2 + rng.gen_range(18);
        let dur_min = 18 + rng.gen_range(65);
        let t = *pick(new_tasks, &mut rng);
        let (when_txt, when_ir) = *pick(REL_WHENS, &mut rng);
        let text = fill(
            pick_tmpl(bank, "multi_workout_and_task", split, &mut rng),
            &[
                ("wtype", wtype),
                ("dist", &dist_km.to_string()),
                ("dur", &dur_min.to_string()),
                ("t", t),
                ("when", when_txt),
            ],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            TargetSpec::MultiDo(vec![
                StepSpec {
                    op: "workout.add",
                    args: vec![
                        ArgSpec::Raw("title", sq(label)),
                        ArgSpec::Raw("kind", sq(wtype)),
                        ArgSpec::Raw("starts", "at('today')".to_owned()),
                        ArgSpec::Measured("distance_m", dist_km, DimUnit::Km),
                        ArgSpec::Measured("moving_s", dur_min, DimUnit::Min),
                    ],
                },
                StepSpec {
                    op: "task.add",
                    args: vec![
                        ArgSpec::Raw("title", sq(t)),
                        ArgSpec::Raw("due", format!("at('{when_ir}')")),
                    ],
                },
            ]),
            "multi_workout_and_task",
        );
    }

    for _ in 0..rc(50, 5) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let tasks: Vec<_> = w.spec.tasks.iter().filter(|t| !t.trashed).collect();
        if tasks.is_empty() {
            continue;
        }
        let tk = tasks[rng.gen_range(tasks.len())];
        let Some(item) = w.entities.by_key.get(&tk.key).cloned() else {
            continue;
        };
        let tag = pick(&w.spec.tags, &mut rng).as_str();
        let text = fill(
            pick_tmpl(bank, "contrast_tag_task", split, &mut rng),
            &[("item_ref", tk.title.as_str()), ("tag", tag)],
        );
        push_with_ctx(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            None,
            None,
            Vec::new(),
            None,
            TargetSpec::Do {
                op: "tag.add",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "task",
                        item,
                        fallback_name: Some(tk.title.clone()),
                    },
                    ArgSpec::Raw("label", sq(tag)),
                ],
            },
            false,
            true,
            "contrast_tag_task",
        );
    }

    for _ in 0..rc(50, 5) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let (kind, item, raw_title) = if rng.gen_range(2) == 0 {
            let tasks: Vec<_> = w.spec.tasks.iter().filter(|t| !t.trashed).collect();
            let tk = tasks[rng.gen_range(tasks.len())];
            let Some(it) = w.entities.by_key.get(&tk.key).cloned() else {
                continue;
            };
            ("task", it, tk.title.clone())
        } else {
            let notes: Vec<_> = w.spec.notes.iter().filter(|n| !n.trashed).collect();
            let nt = notes[rng.gen_range(notes.len())];
            let Some(it) = w.entities.by_key.get(&nt.key).cloned() else {
                continue;
            };
            ("note", it, nt.title.clone())
        };
        let text = fill(
            pick_tmpl(bank, "contrast_star_item", split, &mut rng),
            &[("item_ref", raw_title.as_str())],
        );
        push_with_ctx(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            None,
            None,
            Vec::new(),
            None,
            TargetSpec::Do {
                op: "flag.set/starred",
                args: vec![ArgSpec::EntityRef {
                    field: "id",
                    kind,
                    item,
                    fallback_name: Some(raw_title),
                }],
            },
            false,
            true,
            "contrast_star_item",
        );
    }

    for _ in 0..rc(140, 12) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let tasks: Vec<_> = w
            .spec
            .tasks
            .iter()
            .filter(|t| !t.done && !t.trashed)
            .collect();
        if tasks.is_empty() {
            continue;
        }
        let tk = tasks[rng.gen_range(tasks.len())];
        let Some(item) = w.entities.by_key.get(&tk.key).cloned() else {
            continue;
        };
        let (prio_disp, prio_ir) = *pick(
            &[
                ("high", "high"),
                ("urgent", "high"),
                ("medium", "medium"),
                ("low", "low"),
            ],
            &mut rng,
        );
        let tmpl = pick_tmpl(bank, "contrast_priority_task", split, &mut rng);
        let prio_val = if tmpl.contains("{prio}") {
            prio_ir
        } else {
            "high"
        };
        let text = fill(
            tmpl,
            &[("item_ref", tk.title.as_str()), ("prio", prio_disp)],
        );
        push_with_ctx(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            None,
            None,
            Vec::new(),
            None,
            TargetSpec::Do {
                op: "task.edit",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "task",
                        item,
                        fallback_name: Some(tk.title.clone()),
                    },
                    ArgSpec::Raw(
                        "priority",
                        centraid_domain::apps::reminders::Priority::named(prio_val)
                            .expect("named priority")
                            .value()
                            .to_string(),
                    ),
                ],
            },
            false,
            true,
            "contrast_priority_task",
        );
    }

    for _ in 0..rc(75, 7) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let tasks: Vec<_> = w
            .spec
            .tasks
            .iter()
            .filter(|t| !t.done && !t.trashed)
            .collect();
        if tasks.is_empty() {
            continue;
        }
        let tk = tasks[rng.gen_range(tasks.len())];
        let Some(tk_item) = w.entities.by_key.get(&tk.key).cloned() else {
            continue;
        };
        let text = fill(
            pick_tmpl(bank, "contrast_task_done_lookalike", split, &mut rng),
            &[("t", tk.title.as_str())],
        );
        push_with_ctx(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            None,
            None,
            Vec::new(),
            None,
            TargetSpec::Do {
                op: "task.complete",
                args: vec![ArgSpec::EntityRef {
                    field: "id",
                    kind: "task",
                    item: tk_item,
                    fallback_name: Some(tk.title.clone()),
                }],
            },
            false,
            true,
            "contrast_task_done_lookalike",
        );
    }

    for _ in 0..rc(110, 10) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let lists: Vec<_> = w
            .spec
            .notes
            .iter()
            .filter(|n| !n.trashed && !n.checklist_items.is_empty())
            .collect();
        if lists.is_empty() {
            continue;
        }
        let nt = lists[rng.gen_range(lists.len())];
        let Some(nt_item) = w.entities.by_key.get(&nt.key).cloned() else {
            continue;
        };
        let existing = pick(&nt.checklist_items, &mut rng).as_str();
        let text = fill(
            pick_tmpl(bank, "contrast_checklist_toggle_lookalike", split, &mut rng),
            &[("item", existing), ("nt", nt.title.as_str())],
        );
        push_with_ctx(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            None,
            None,
            Vec::new(),
            None,
            TargetSpec::Do {
                op: "note.toggle_item",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "note",
                        item: nt_item,
                        fallback_name: Some(nt.title.clone()),
                    },
                    ArgSpec::Raw("items", writes::items([existing])),
                ],
            },
            false,
            true,
            "contrast_checklist_toggle_lookalike",
        );
    }

    for _ in 0..rc(55, 5) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        if w.entities.workout_ids.is_empty() {
            continue;
        }
        let wk = w.entities.workout_ids[rng.gen_range(w.entities.workout_ids.len())].clone();
        let new_title = *pick(NEW_WORKOUT_TITLES, &mut rng);
        let dist_km = 4 + rng.gen_range(16);
        let dur_min = 25 + rng.gen_range(50);
        let tmpl = pick_tmpl(bank, "workout_edit_dated", split, &mut rng);
        let text = fill(
            tmpl,
            &[
                ("wk", wk.title.as_str()),
                ("title", new_title),
                ("dist", &dist_km.to_string()),
                ("dur", &dur_min.to_string()),
            ],
        );
        let arg = if tmpl.contains("{title}") {
            ArgSpec::Raw("title", sq(new_title))
        } else if tmpl.contains("{dist}") {
            ArgSpec::Measured("distance_m", dist_km, DimUnit::Km)
        } else {
            ArgSpec::Measured("moving_s", dur_min, DimUnit::Min)
        };
        push_with_ctx(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            None,
            None,
            Vec::new(),
            None,
            TargetSpec::Do {
                op: "workout.edit",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "workout",
                        item: wk.clone(),
                        fallback_name: Some(wk.title),
                    },
                    arg,
                ],
            },
            false,
            true,
            "workout_edit_dated",
        );
    }

    for _ in 0..rc(140, 10) {
        let wi = pick_w(&mut rng);
        let (wkind_disp, wkind_ir, is_noun) = *pick(
            &[
                ("running", "run", false),
                ("runs", "run", true),
                ("jogs", "run", true),
                ("walking", "walk", false),
                ("cycling", "cycle", false),
                ("bike rides", "cycle", true),
                ("swimming", "swim", false),
                ("swims", "swim", true),
                ("hiking", "hike", false),
                ("yoga", "yoga", false),
            ],
            &mut rng,
        );
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let (when_txt, when_ir) = *pick(
            &[
                ("this week", "this week"),
                ("this month", "this month"),
                ("last month", "last month"),
                ("this year", "this year"),
                ("past 30 days", "past 30 days"),
                (m_disp, m_canon),
            ],
            &mut rng,
        );
        let tmpl = if is_noun {
            bank.pick_matching("read_workouts_kind_count", split, &mut rng, |t| {
                !t.contains("went ")
                    && !t.contains("sessions")
                    && !t.contains("workouts")
                    && !t.contains("do {wkind}")
                    && !t.contains("got {wkind}")
                    && !t.contains("did {wkind}")
                    && !t.contains("activities")
                    && !t.contains("outings")
                    && !t.contains("logs")
                    && !t.contains("log ")
            })
            .unwrap_or_else(|| pick_tmpl(bank, "read_workouts_kind_count", split, &mut rng))
        } else {
            pick_tmpl(bank, "read_workouts_kind_count", split, &mut rng)
        };
        let text = fill(tmpl, &[("wkind", wkind_disp), ("when", when_txt)]);
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "count(*)",
                "workout",
                &format!("kind = {} AND during('{when_ir}')", sq(wkind_ir)),
            )),
            "read_workouts_kind_count",
        );
    }

    for _ in 0..rc(75, 6) {
        let wi = pick_w(&mut rng);
        let (ev_phrase, ev_topic) = *pick(
            &[
                ("running club meetings", "running club"),
                ("group run events", "group run"),
                ("running club sessions", "running club"),
                ("run club meetups", "run club"),
                ("jogging group events", "jogging group"),
                ("track club meetings", "track club"),
            ],
            &mut rng,
        );
        let (m_disp, m_canon) = *pick(MONTHS, &mut rng);
        let (when_txt, when_ir) = *pick(
            &[
                ("this week", "this week"),
                ("this month", "this month"),
                ("last month", "last month"),
                ("this year", "this year"),
                ("past 30 days", "past 30 days"),
                (m_disp, m_canon),
            ],
            &mut rng,
        );
        let text = fill(
            pick_tmpl(bank, "contrast_events_running_count", split, &mut rng),
            &[("ev_phrase", ev_phrase), ("when", when_txt)],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S3,
            wi,
            text,
            TargetSpec::Fixed(select_where(
                "count(*)",
                "event",
                &format!("about({}) AND during('{when_ir}')", sq(ev_topic)),
            )),
            "contrast_events_running_count",
        );
    }

    for _ in 0..rc(45, 5) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let eligible: Vec<_> = w
            .entities
            .touch_ids
            .iter()
            .filter(|(_, p_title)| !p_title.starts_with(&w.spec.twin_first))
            .collect();
        if eligible.is_empty() {
            continue;
        }
        let (t_item, p_title) = eligible[rng.gen_range(eligible.len())].clone();
        let note_body = *pick(TOUCH_NOTES, &mut rng);
        let text = fill(
            pick_tmpl(bank, "contrast_touch_edit_amend", split, &mut rng),
            &[("p", p_title.as_str()), ("notes", note_body)],
        );
        push_with_ctx(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            None,
            None,
            Vec::new(),
            None,
            TargetSpec::Do {
                op: "touch.edit",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "touch",
                        item: t_item,
                        fallback_name: None,
                    },
                    ArgSpec::Raw("notes", sq(note_body)),
                ],
            },
            false,
            true,
            "touch_edit_amend",
        );
    }

    for _ in 0..rc(45, 5) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let people: Vec<_> = w
            .spec
            .people
            .iter()
            .filter(|p| !p.trashed && !p.title.starts_with(&w.spec.twin_first))
            .collect();
        if people.is_empty() {
            continue;
        }
        let p = people[rng.gen_range(people.len())];
        let Some(p_item) = w.entities.by_key.get(&p.key).cloned() else {
            continue;
        };
        let (wd_disp, wd_ir) = *pick(WEEKDAYS, &mut rng);
        let (when_txt, when_ir) = pick(
            &[
                ("today", "today".to_owned()),
                ("yesterday", "yesterday".to_owned()),
                (wd_disp, format!("last {wd_ir}")),
            ],
            &mut rng,
        )
        .clone();
        let text = fill(
            pick_tmpl(bank, "contrast_touch_log_fresh", split, &mut rng),
            &[("p", p.title.as_str()), ("when", when_txt)],
        );
        push_with_ctx(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            None,
            None,
            Vec::new(),
            None,
            TargetSpec::Do {
                op: "touch.add",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "people",
                        kind: "person",
                        item: p_item,
                        fallback_name: Some(p.title.clone()),
                    },
                    ArgSpec::Raw("kind", sq("call")),
                    ArgSpec::Raw("starts", format!("at('{when_ir}')")),
                ],
            },
            false,
            true,
            "touch_log_fresh",
        );
    }

    for _ in 0..rc(65, 6) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        if w.entities.split_txns.is_empty() {
            continue;
        }
        let sp = w.entities.split_txns[rng.gen_range(w.entities.split_txns.len())].clone();
        let amt1_s = format!("{}{}", w.spec.currency_sym, sp.amt1);
        let amt2_s = format!("{}{}", w.spec.currency_sym, sp.amt2);
        let text = fill(
            pick_tmpl(bank, "contrast_txn_split_vs_eval", split, &mut rng),
            &[
                ("shop", &sp.item.title),
                ("amt1", &amt1_s),
                ("cat1", &sp.cat1_title),
                ("amt2", &amt2_s),
                ("cat2", &sp.cat2_title),
            ],
        );
        let splits = sp.splits();
        push_with_ctx(
            &mut candidates,
            &mut rng,
            Slice::S4,
            wi,
            text,
            None,
            None,
            Vec::new(),
            None,
            TargetSpec::Do {
                op: "txn.split",
                args: vec![
                    ArgSpec::EntityRef {
                        field: "id",
                        kind: "txn",
                        item: sp.item.clone(),
                        fallback_name: Some(sp.item.title),
                    },
                    ArgSpec::Raw("splits", splits),
                ],
            },
            false,
            true,
            "contrast_txn_split_vs_eval",
        );
    }

    for _ in 0..rc(50, 5) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let (ckind, child_table, fk_kind, fk_col, item) = match rng.gen_range(4) {
            0 if !w.entities.album_ids.is_empty() => (
                "album",
                "photo",
                "album",
                "album_id",
                w.entities.album_ids[rng.gen_range(w.entities.album_ids.len())].clone(),
            ),
            1 if !w.entities.folder_ids.is_empty() => (
                "folder",
                "document",
                "folder",
                "parent_id",
                w.entities.folder_ids[rng.gen_range(w.entities.folder_ids.len())].clone(),
            ),
            2 if !w.entities.notebook_ids.is_empty() => (
                "notebook",
                "note",
                "notebook",
                "parent_id",
                w.entities.notebook_ids[rng.gen_range(w.entities.notebook_ids.len())].clone(),
            ),
            _ if !w.entities.list_ids.is_empty() => (
                "list",
                "task",
                "task_list",
                "parent_id",
                w.entities.list_ids[rng.gen_range(w.entities.list_ids.len())].clone(),
            ),
            _ => continue,
        };
        let text = fill(
            pick_tmpl(bank, "contrast_container_contents", split, &mut rng),
            &[("ckind", ckind), ("name", item.title.as_str())],
        );
        push_with_ctx(
            &mut candidates,
            &mut rng,
            Slice::S1,
            wi,
            text,
            None,
            None,
            Vec::new(),
            None,
            TargetSpec::SelectMatch {
                table: child_table,
                cols: "*",
                kind: fk_kind,
                item: item.clone(),
                template: format!("{fk_col} = ref({{h}})"),
                fallback_ref_in_text: Some(item.title),
            },
            false,
            true,
            "contrast_container_contents",
        );
    }

    for _ in 0..rc(65, 6) {
        let wi = pick_w(&mut rng);
        let text = pick_tmpl(bank, "guide_locker_wall_distracted", split, &mut rng).to_owned();
        push_with_ctx(
            &mut candidates,
            &mut rng,
            Slice::S5,
            wi,
            text,
            None,
            None,
            Vec::new(),
            None,
            TargetSpec::Fixed("OPEN(\"locker.wall\")".to_owned()),
            true,
            false,
            "locker_wall_distracted",
        );
    }

    for _ in 0..rc(40, 4) {
        let wi = pick_w(&mut rng);
        let pct = *pick(&[5usize, 8, 10, 12, 15, 18, 20, 25], &mut rng);
        let amt_n = (2 + rng.gen_range(40)) * 50;
        let kind = *pick(
            &["tip", "tax", "GST", "VAT", "discount", "service fee"],
            &mut rng,
        );
        let text = fill(
            pick_tmpl(bank, "eval_tax_tip_amount_only", split, &mut rng),
            &[
                ("num", &pct.to_string()),
                ("amt_num", &amt_n.to_string()),
                ("kind", kind),
            ],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S6,
            wi,
            text,
            TargetSpec::Fixed(format!("EVAL {pct}% * {amt_n}")),
            "eval_tax_tip_amount_only",
        );
    }

    for _ in 0..rc(40, 4) {
        let wi = pick_w(&mut rng);
        let b = (2 + rng.gen_range(19)) * 5;
        let a = 1 + rng.gen_range(b - 1);
        let text = fill(
            pick_tmpl(bank, "eval_fraction_percent", split, &mut rng),
            &[("a", &a.to_string()), ("b", &b.to_string())],
        );
        let expr = format!("EVAL ({a} / {b}) in %");
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S6,
            wi,
            text,
            TargetSpec::Fixed(expr),
            "eval_fraction_percent",
        );
    }

    for _ in 0..rc(40, 4) {
        let wi = pick_w(&mut rng);
        let yr = 1970 + rng.gen_range(55);
        let mo = 1 + rng.gen_range(12);
        let dy = 1 + rng.gen_range(28);
        let iso = format!("{yr:04}-{mo:02}-{dy:02}");
        let text = fill(
            pick_tmpl(bank, "eval_historic_weekday", split, &mut rng),
            &[("iso_date", iso.as_str())],
        );
        push_s(
            &mut candidates,
            &mut rng,
            Slice::S6,
            wi,
            text,
            TargetSpec::Fixed(format!("EVAL weekday('{iso}')")),
            "eval_historic_weekday",
        );
    }

    let ord_words = ["first", "second", "third", "fourth", "fifth"];
    for _ in 0..rc(140, 10) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let (prev_ask, prev_stmt, pool, op_choices): (
            String,
            String,
            Vec<VaultMatch>,
            &[(&str, &str)],
        ) = match rng.gen_range(5) {
            0 => {
                let items: Vec<VaultMatch> = w
                    .spec
                    .tasks
                    .iter()
                    .filter(|t| !t.done && !t.trashed)
                    .filter_map(|t| {
                        let it = w.entities.by_key.get(&t.key)?;
                        Some(VaultMatch {
                            handle: String::new(),
                            kind: "task".to_owned(),
                            entity_id: it.id.clone(),
                            title: t.title.clone(),
                            detail: "open".to_owned(),
                            overlap_words: Vec::new(),
                        })
                    })
                    .take(5)
                    .collect();
                (
                    "show my open tasks".to_owned(),
                    select_where("*", "task", "status = 'open'"),
                    items,
                    &[
                        ("complete", "task.complete"),
                        ("finish", "task.complete"),
                        ("star", "flag.set/starred"),
                        ("delete", "entity.trash"),
                    ],
                )
            }
            1 => {
                let items: Vec<VaultMatch> = w
                    .spec
                    .notes
                    .iter()
                    .filter(|n| !n.trashed)
                    .filter_map(|n| {
                        let it = w.entities.by_key.get(&n.key)?;
                        Some(VaultMatch {
                            handle: String::new(),
                            kind: "note".to_owned(),
                            entity_id: it.id.clone(),
                            title: n.title.clone(),
                            detail: "note".to_owned(),
                            overlap_words: Vec::new(),
                        })
                    })
                    .take(5)
                    .collect();
                (
                    "list my notes".to_owned(),
                    select_cols("*", "note"),
                    items,
                    &[
                        ("star", "flag.set/starred"),
                        ("archive", "flag.set/archived"),
                        ("delete", "entity.trash"),
                    ],
                )
            }
            2 => {
                let items: Vec<VaultMatch> = w
                    .spec
                    .events
                    .iter()
                    .filter(|e| !e.trashed && !e.cancelled)
                    .filter_map(|e| {
                        let it = w.entities.by_key.get(&e.key)?;
                        Some(VaultMatch {
                            handle: String::new(),
                            kind: "event".to_owned(),
                            entity_id: it.id.clone(),
                            title: e.title.clone(),
                            detail: "event".to_owned(),
                            overlap_words: Vec::new(),
                        })
                    })
                    .take(5)
                    .collect();
                (
                    "what events do I have this week".to_owned(),
                    select_where("*", "event", "during('this week')"),
                    items,
                    &[("cancel", "event.cancel"), ("delete", "entity.trash")],
                )
            }
            3 => {
                let items: Vec<VaultMatch> = w
                    .spec
                    .docs
                    .iter()
                    .filter(|d| !d.trashed)
                    .filter_map(|d| {
                        let it = w.entities.by_key.get(&d.key)?;
                        Some(VaultMatch {
                            handle: String::new(),
                            kind: "document".to_owned(),
                            entity_id: it.id.clone(),
                            title: d.title.clone(),
                            detail: "document".to_owned(),
                            overlap_words: Vec::new(),
                        })
                    })
                    .take(5)
                    .collect();
                (
                    "show my documents".to_owned(),
                    select_cols("*", "document"),
                    items,
                    &[("star", "flag.set/starred"), ("delete", "entity.trash")],
                )
            }
            _ => {
                let dup_title = *pick(
                    &[
                        "Sunset at coast",
                        "Dinner photo",
                        "Park walk",
                        "Morning coffee",
                    ],
                    &mut rng,
                );
                let details = [
                    "14 Jun · Marina Bay",
                    "22 Aug · Goa Coast",
                    "03 Sep · Botanical Park",
                    "19 Nov · Old Quarter",
                    "28 Dec · Lakefront",
                ];
                let items: Vec<VaultMatch> = w
                    .entities
                    .photo_ids
                    .iter()
                    .take(5)
                    .enumerate()
                    .map(|(i, p)| VaultMatch {
                        handle: String::new(),
                        kind: "photo".to_owned(),
                        entity_id: p.id.clone(),
                        title: dup_title.to_owned(),
                        detail: details[i % details.len()].to_owned(),
                        overlap_words: Vec::new(),
                    })
                    .collect();
                (
                    "show my photos".to_owned(),
                    select_cols("*", "photo"),
                    items,
                    &[("star", "flag.set/starred"), ("delete", "entity.trash")],
                )
            }
        };
        if pool.len() < 2 {
            continue;
        }
        let k = (2 + rng.gen_range(4)).min(pool.len());
        let mut prev_results: Vec<VaultMatch> = pool.into_iter().take(k).collect();
        for (i, r) in prev_results.iter_mut().enumerate() {
            r.handle = format!("@r{}", i + 1);
        }
        let target_idx = rng.gen_range(k);
        let ord_txt = if target_idx + 1 == k && rng.gen_range(4) == 0 {
            "last"
        } else {
            ord_words[target_idx]
        };
        let (op_word, op) = *pick(op_choices, &mut rng);
        let text = fill(
            pick_tmpl(bank, "mt2_select_to_do_result", split, &mut rng),
            &[("op_word", op_word), ("ord", ord_txt)],
        );
        let target_ir = write(schema, op, [("id", format!("ref(@r{})", target_idx + 1))])?;
        push_with_ctx(
            &mut candidates,
            &mut rng,
            Slice::S7,
            wi,
            text,
            Some(prev_ask),
            Some(prev_stmt),
            prev_results,
            None,
            TargetSpec::Fixed(target_ir),
            true,
            true,
            "mt2_select_to_do_result",
        );
    }

    for _ in 0..rc(90, 6) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let (prev_ask, prev_stmt, prev_results, noun, when_txt, target_ir) = match rng.gen_range(4)
        {
            0 => {
                let people: Vec<_> = w
                    .spec
                    .people
                    .iter()
                    .filter(|p| !p.trashed && !p.title.starts_with(&w.spec.twin_first))
                    .collect();
                if people.is_empty() {
                    continue;
                }
                let p = people[rng.gen_range(people.len())];
                let Some(it) = w.entities.by_key.get(&p.key) else {
                    continue;
                };
                (
                    format!("save a note on {} about dinner plans", p.title),
                    write(
                        schema,
                        "person.add_note",
                        [
                            ("id", format!("ref({})", sq(&p.title))),
                            ("title", "'Dinner'".to_owned()),
                            ("body", "'prefers spicy'".to_owned()),
                        ],
                    )?,
                    vec![VaultMatch {
                        handle: "@r1".to_owned(),
                        kind: "person".to_owned(),
                        entity_id: it.id.clone(),
                        title: p.title.clone(),
                        detail: p.role.clone(),
                        overlap_words: Vec::new(),
                    }],
                    format!("notes for {}", p.title),
                    "today",
                    select_where(
                        "*",
                        "note",
                        &format!("about_person = ref({})", sq(&p.title)),
                    ),
                )
            }
            1 => {
                let (when_t, when_i) = *pick(REL_WHENS, &mut rng);
                let tk = *pick(new_tasks, &mut rng);
                (
                    format!("add task {tk} due {when_t}"),
                    write(
                        schema,
                        "task.add",
                        [("title", sq(tk)), ("due", format!("at('{when_i}')"))],
                    )?,
                    Vec::new(),
                    "tasks".to_owned(),
                    when_t,
                    select_where("*", "task", &format!("during('{when_i}')")),
                )
            }
            2 => {
                let (when_t, when_i) = *pick(REL_TIMED_WHENS, &mut rng);
                let ev = *pick(new_events, &mut rng);
                (
                    format!("schedule {ev} {when_t} at 2pm"),
                    write(
                        schema,
                        "event.add",
                        [
                            ("title", sq(ev)),
                            ("starts", format!("at('{when_i} 14:00')")),
                        ],
                    )?,
                    Vec::new(),
                    "calendar".to_owned(),
                    when_t,
                    select_where("*", "event", &format!("during('{when_i}')")),
                )
            }
            _ => {
                let shop = w.spec.cafe_name.as_str();
                let val = if w.spec.currency == "INR" { 240 } else { 16 };
                (
                    format!("log {}{val} at {shop}", w.spec.currency_sym),
                    write(
                        schema,
                        "txn.add",
                        [
                            ("title", sq(shop)),
                            ("amount", val.to_string()),
                            ("flow", "out".to_owned()),
                        ],
                    )?,
                    Vec::new(),
                    "spending".to_owned(),
                    "this month",
                    select_where("*", "txn", "flow = 'out' AND during('this month')"),
                )
            }
        };
        let text = fill(
            pick_tmpl(bank, "mt2_do_to_select", split, &mut rng),
            &[("noun", noun.as_str()), ("when", when_txt)],
        );
        push_with_ctx(
            &mut candidates,
            &mut rng,
            Slice::S7,
            wi,
            text,
            Some(prev_ask),
            Some(prev_stmt),
            prev_results,
            None,
            TargetSpec::Fixed(target_ir),
            true,
            true,
            "mt2_do_to_select",
        );
    }

    for _ in 0..rc(75, 6) {
        let wi = pick_w(&mut rng);
        let (_, cat_ir) = *pick(CATS, &mut rng);
        let (_, m_canon) = *pick(MONTHS, &mut rng);
        let (prev_ask, prev_stmt, prev_val, target_ir) = match rng.gen_range(4) {
            0 => (
                format!("how much did I spend on {cat_ir} in {m_canon}"),
                select_where(
                    "sum(amount)",
                    "txn",
                    &format!(
                        "flow = 'out' AND about({}) AND during('{m_canon}')",
                        sq(cat_ir)
                    ),
                ),
                (150 + rng.gen_range(1650)).to_string(),
                select_where(
                    "*",
                    "txn",
                    &format!(
                        "flow = 'out' AND about({}) AND during('{m_canon}')",
                        sq(cat_ir)
                    ),
                ),
            ),
            1 => (
                "how many open tasks do I have".to_owned(),
                select_where("count(*)", "task", "status = 'open'"),
                (3 + rng.gen_range(15)).to_string(),
                select_where("*", "task", "status = 'open'"),
            ),
            2 => (
                format!("how many runs did I log in {m_canon}"),
                select_where(
                    "count(*)",
                    "workout",
                    &format!("about('running') AND during('{m_canon}')"),
                ),
                (2 + rng.gen_range(12)).to_string(),
                select_where(
                    "*",
                    "workout",
                    &format!("about('running') AND during('{m_canon}')"),
                ),
            ),
            _ => (
                format!("average {cat_ir} payment in {m_canon}"),
                select_where(
                    "avg(amount)",
                    "txn",
                    &format!(
                        "flow = 'out' AND about({}) AND during('{m_canon}')",
                        sq(cat_ir)
                    ),
                ),
                (18 + rng.gen_range(122)).to_string(),
                select_where(
                    "*",
                    "txn",
                    &format!(
                        "flow = 'out' AND about({}) AND during('{m_canon}')",
                        sq(cat_ir)
                    ),
                ),
            ),
        };
        let text = pick_tmpl(bank, "mt2_agg_to_list", split, &mut rng).to_owned();
        push_with_ctx(
            &mut candidates,
            &mut rng,
            Slice::S7,
            wi,
            text,
            Some(prev_ask),
            Some(prev_stmt),
            Vec::new(),
            Some(prev_val),
            TargetSpec::Fixed(target_ir),
            true,
            true,
            "mt2_agg_to_list",
        );
    }

    for _ in 0..rc(75, 6) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let lists: Vec<_> = w
            .spec
            .notes
            .iter()
            .filter(|n| !n.trashed && !n.checklist_items.is_empty())
            .collect();
        if lists.is_empty() {
            continue;
        }
        let nt = lists[rng.gen_range(lists.len())];
        let Some(nt_item) = w.entities.by_key.get(&nt.key) else {
            continue;
        };
        let added = *pick(NEW_ITEMS, &mut rng);
        let target_item = pick(&nt.checklist_items, &mut rng).as_str();
        let tmpl = pick_tmpl(bank, "mt2_note_op_switch", split, &mut rng);
        let low = tmpl.to_ascii_lowercase();
        let op = if low.contains("remov")
            || low.contains("delete")
            || low.contains("drop")
            || low.contains("take ")
            || low.contains("scratch")
            || low.contains("come off")
            || low.contains("no longer")
        {
            "note.remove_item"
        } else {
            "note.toggle_item"
        };
        let text = fill(tmpl, &[("item", target_item), ("nt", nt.title.as_str())]);
        let prev_ask = format!("add {added} to {}", nt.title);
        let prev_stmt = write(
            schema,
            "note.append",
            [
                ("id", format!("ref({})", sq(&nt.title))),
                ("items", writes::items([added])),
            ],
        )?;
        let prev_results = vec![VaultMatch {
            handle: "@r1".to_owned(),
            kind: "note".to_owned(),
            entity_id: nt_item.id.clone(),
            title: nt.title.clone(),
            detail: format!("checklist · {} items", nt.checklist_items.len()),
            overlap_words: Vec::new(),
        }];
        let target_ir = write(
            schema,
            op,
            [
                ("id", "ref(@r1)".to_owned()),
                ("items", writes::items([target_item])),
            ],
        )?;
        push_with_ctx(
            &mut candidates,
            &mut rng,
            Slice::S7,
            wi,
            text,
            Some(prev_ask),
            Some(prev_stmt),
            prev_results,
            None,
            TargetSpec::Fixed(target_ir),
            false,
            true,
            "mt2_note_op_switch",
        );
    }

    for _ in 0..rc(55, 4) {
        let wi = pick_w(&mut rng);
        let a = (2 + rng.gen_range(20)) * 50;
        let b = (1 + rng.gen_range(12)) * 25;
        let total = a + b;
        let ways = 2 + rng.gen_range(7);
        let tmpl = pick_tmpl(bank, "mt2_eval_prev_share", split, &mut rng);
        let low = tmpl.to_ascii_lowercase();
        let target_ir = if low.contains("halv") || low.contains("half") || !tmpl.contains("{num}") {
            "EVAL $prev / 2".to_owned()
        } else {
            format!("EVAL $prev / {ways}")
        };
        let text = fill(tmpl, &[("num", &ways.to_string())]);
        push_with_ctx(
            &mut candidates,
            &mut rng,
            Slice::S7,
            wi,
            text,
            Some(format!("what is {a} + {b}")),
            Some(format!("EVAL {a} + {b}")),
            Vec::new(),
            Some(total.to_string()),
            TargetSpec::Fixed(target_ir),
            true,
            true,
            "mt2_eval_prev_share",
        );
    }

    for _ in 0..rc(55, 4) {
        let wi = pick_w(&mut rng);
        let pct = *pick(&[5usize, 10, 12, 15, 18, 20, 25], &mut rng);
        let (prev_ask, prev_stmt, prev_val) = if rng.gen_range(2) == 0 {
            let (_, cat_ir) = *pick(CATS, &mut rng);
            let (_, m_canon) = *pick(MONTHS, &mut rng);
            let amt = 150 + rng.gen_range(1650);
            (
                format!("how much did I spend on {cat_ir} in {m_canon}"),
                select_where(
                    "sum(amount)",
                    "txn",
                    &format!(
                        "flow = 'out' AND about({}) AND during('{m_canon}')",
                        sq(cat_ir)
                    ),
                ),
                amt.to_string(),
            )
        } else {
            let a = (2 + rng.gen_range(25)) * 25;
            let b = (1 + rng.gen_range(15)) * 25;
            (
                format!("what is {a} + {b}"),
                format!("EVAL {a} + {b}"),
                (a + b).to_string(),
            )
        };
        let tmpl = pick_tmpl(bank, "mt2_eval_prev_pct", split, &mut rng);
        let low = tmpl.to_ascii_lowercase();
        let target_ir = if low.contains("off")
            || low.contains("discount")
            || low.contains("subtract")
            || low.contains("reduction")
            || low.contains("knock")
            || low.contains("less ")
        {
            format!("EVAL $prev - ({pct}% * $prev)")
        } else if low.contains("add ")
            || low.contains("plus ")
            || low.contains("include ")
            || low.contains("with ")
            || low.contains("upward")
            || low.contains("tack on")
            || low.contains("stick ")
            || low.contains("included")
            || low.contains("goes on")
            || (low.contains("after ") && low.contains("tax"))
        {
            format!("EVAL $prev + {pct}% * $prev")
        } else {
            format!("EVAL {pct}% * $prev")
        };
        let text = fill(tmpl, &[("num", &pct.to_string())]);
        push_with_ctx(
            &mut candidates,
            &mut rng,
            Slice::S7,
            wi,
            text,
            Some(prev_ask),
            Some(prev_stmt),
            Vec::new(),
            Some(prev_val),
            TargetSpec::Fixed(target_ir),
            true,
            true,
            "mt2_eval_prev_pct",
        );
    }

    for _ in 0..rc(65, 5) {
        let wi = pick_w(&mut rng);
        let (day_disp, day_ir) = *pick(REL_TIMED_WHENS, &mut rng);
        let i1 = rng.gen_range(TIMES.len());
        let i2 = (i1 + 1 + rng.gen_range(TIMES.len() - 1)) % TIMES.len();
        let (t1_txt, t1_ir) = TIMES[i1];
        let (t2_txt, t2_ir) = TIMES[i2];
        let (prev_ask, prev_stmt) = if rng.gen_range(2) == 0 {
            (
                format!("am I free {day_disp} at {t1_txt}"),
                select_scalar(&format!("free_at('{day_ir} {t1_ir}')")),
            )
        } else {
            (
                format!("what's on my calendar {day_disp}"),
                select_where("*", "event", &format!("during('{day_ir}')")),
            )
        };
        let text = fill(
            pick_tmpl(bank, "mt2_free_at_shift", split, &mut rng),
            &[("time", t2_txt)],
        );
        push_with_ctx(
            &mut candidates,
            &mut rng,
            Slice::S7,
            wi,
            text,
            Some(prev_ask),
            Some(prev_stmt),
            Vec::new(),
            None,
            TargetSpec::Fixed(select_scalar(&format!("free_at('{day_ir} {t2_ir}')"))),
            true,
            true,
            "mt2_free_at_shift",
        );
    }

    for _ in 0..rc(90, 6) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let tmpl = pick_tmpl(bank, "mt2_pending_patch_extra", split, &mut rng);
        let prio = *pick(&["high", "medium", "low"], &mut rng);
        let (tm_txt, tm_ir) = *pick(TIMES, &mut rng);
        let new_val = if w.spec.currency == "INR" {
            160 + rng.gen_range(950)
        } else {
            12 + rng.gen_range(95)
        };
        let (raw_amt, clean_amt) = amt_text(&w.spec, new_val, &mut rng);
        let new_t = *pick(new_tasks, &mut rng);
        let text = fill(
            tmpl,
            &[
                ("prio", prio),
                ("amt", raw_amt.as_str()),
                ("time", tm_txt),
                ("title", new_t),
            ],
        );
        let (prev_ask, prev_stmt, pending_txt, op_id, target_ir) = if tmpl.contains("{prio}") {
            let tk = *pick(new_tasks, &mut rng);
            (
                format!("add task {tk} due tomorrow"),
                write(
                    schema,
                    "task.add",
                    [("title", sq(tk)), ("due", "at('tomorrow')".to_owned())],
                )?,
                format!("Add task \"{tk}\" due tomorrow"),
                "task.add",
                write(
                    schema,
                    "task.add",
                    [
                        ("title", sq(tk)),
                        ("due", "at('tomorrow')".to_owned()),
                        (
                            "priority",
                            centraid_domain::apps::reminders::Priority::named(prio)
                                .expect("named priority")
                                .value()
                                .to_string(),
                        ),
                    ],
                )?,
            )
        } else if tmpl.contains("{amt}") {
            let shop = w.spec.cafe_name.as_str();
            let old_val = if w.spec.currency == "INR" { 260 } else { 18 };
            (
                format!("log {}{old_val} at {shop}", w.spec.currency_sym),
                write(
                    schema,
                    "txn.add",
                    [
                        ("title", sq(shop)),
                        ("amount", old_val.to_string()),
                        ("flow", "out".to_owned()),
                    ],
                )?,
                format!("Add expense \"{shop}\" {}{old_val}", w.spec.currency_sym),
                "txn.add",
                write(
                    schema,
                    "txn.add",
                    [
                        ("title", sq(shop)),
                        ("amount", clean_amt),
                        ("flow", "out".to_owned()),
                    ],
                )?,
            )
        } else if tmpl.contains("{time}") {
            let ev = *pick(new_events, &mut rng);
            (
                format!("schedule {ev} tomorrow at 2pm"),
                write(
                    schema,
                    "event.add",
                    [
                        ("title", sq(ev)),
                        ("starts", "at('tomorrow 14:00')".to_owned()),
                    ],
                )?,
                format!("Add event \"{ev}\" tomorrow at 2:00 PM"),
                "event.add",
                write(
                    schema,
                    "event.add",
                    [
                        ("title", sq(ev)),
                        ("starts", format!("at('tomorrow {tm_ir}')")),
                    ],
                )?,
            )
        } else {
            let old_t = *pick(new_tasks, &mut rng);
            if old_t == new_t {
                continue;
            }
            (
                format!("add task {old_t} due tomorrow"),
                write(
                    schema,
                    "task.add",
                    [("title", sq(old_t)), ("due", "at('tomorrow')".to_owned())],
                )?,
                format!("Add task \"{old_t}\" due tomorrow"),
                "task.add",
                write(
                    schema,
                    "task.add",
                    [("title", sq(new_t)), ("due", "at('tomorrow')".to_owned())],
                )?,
            )
        };
        candidates.push(Candidate {
            slice: Slice::S7,
            world_idx: wi,
            anchor: random_anchor(&mut rng),
            hour: 11,
            minute: 0,
            user_text: text,
            prev_ask: Some(prev_ask),
            prev_stmt: Some(prev_stmt),
            prev_results: Vec::new(),
            prev_val: None,
            focus: None,
            pending: Some(pending_txt.clone()),
            pending_proposal: Some(Proposal {
                id: "mt2_p".to_owned(),
                op: op_id.to_owned(),
                ready: true,
                destructive: false,
                calls: Vec::new(),
                fields: Vec::new(),
                missing_slots: Vec::new(),
                summary_lines: vec![pending_txt],
                editor_route: None,
                pre_images: BTreeMap::new(),
            }),
            undo: None,
            extra_actions: Vec::new(),
            ocr_lines: Vec::new(),
            image_card: None,
            target_builder: TargetSpec::Fixed(target_ir),
            allow_repeat_text: true,
            allow_typo: true,
            pair: None,
            tag: "mt2_pending_patch_extra",
        });
    }

    for _ in 0..rc(65, 5) {
        let wi = pick_w(&mut rng);
        let w = &worlds[wi];
        let (prev_ask, prev_stmt, prev_results, prev_val) = if rng.gen_range(2) == 0 {
            let results: Vec<VaultMatch> = w
                .spec
                .tasks
                .iter()
                .filter(|t| !t.done && !t.trashed)
                .filter_map(|t| {
                    let it = w.entities.by_key.get(&t.key)?;
                    Some(VaultMatch {
                        handle: String::new(),
                        kind: "task".to_owned(),
                        entity_id: it.id.clone(),
                        title: t.title.clone(),
                        detail: "open".to_owned(),
                        overlap_words: Vec::new(),
                    })
                })
                .take(1 + rng.gen_range(4))
                .enumerate()
                .map(|(i, mut m)| {
                    m.handle = format!("@r{}", i + 1);
                    m
                })
                .collect();
            (
                "show my open tasks".to_owned(),
                select_where("*", "task", "status = 'open'"),
                results,
                None,
            )
        } else {
            let (ask, stmt, val) = match rng.gen_range(3) {
                0 => {
                    let (_, cat_ir) = *pick(CATS, &mut rng);
                    let (_, m_canon) = *pick(MONTHS, &mut rng);
                    let amt = 120 + rng.gen_range(980);
                    (
                        format!("how much did I spend on {cat_ir} in {m_canon}"),
                        select_where(
                            "sum(amount)",
                            "txn",
                            &format!(
                                "flow = 'out' AND about({}) AND during('{m_canon}')",
                                sq(cat_ir)
                            ),
                        ),
                        amt.to_string(),
                    )
                }
                1 => {
                    let cnt = 3 + rng.gen_range(15);
                    (
                        "how many open tasks do I have".to_owned(),
                        select_where("count(*)", "task", "status = 'open'"),
                        cnt.to_string(),
                    )
                }
                _ => {
                    let a = (2 + rng.gen_range(25)) * 25;
                    let b = (1 + rng.gen_range(15)) * 25;
                    (
                        format!("what is {a} + {b}"),
                        format!("EVAL {a} + {b}"),
                        (a + b).to_string(),
                    )
                }
            };
            (ask, stmt, Vec::new(), Some(val))
        };
        let (text, target_ir) = match rng.gen_range(5) {
            0 => {
                let topic = *pick(knowledge, &mut rng);
                let text = fill(
                    pick_tmpl(bank, "chat_knowledge", split, &mut rng),
                    &[("topic", topic)],
                );
                (text, "CHAT()".to_owned())
            }
            1 => {
                let text = pick_tmpl(bank, "read_accounts_list", split, &mut rng).to_owned();
                (text, select_cols("*", "account"))
            }
            2 => {
                let pct = 5 + rng.gen_range(25);
                let amt_n = (2 + rng.gen_range(30)) * 50;
                let text = fill(
                    pick_tmpl(bank, "eval_percent_of", split, &mut rng),
                    &[("num", &pct.to_string()), ("amt_num", &amt_n.to_string())],
                );
                (text, format!("EVAL {pct}% * {amt_n}"))
            }
            3 => {
                let (when_txt, when_ir) = *pick(REL_WHENS, &mut rng);
                let text = fill(
                    pick_tmpl(bank, "read_events_when", split, &mut rng),
                    &[("when", when_txt)],
                );
                (
                    text,
                    select_where("*", "event", &format!("during('{when_ir}')")),
                )
            }
            _ => {
                let t = *pick(new_tasks, &mut rng);
                let (when_txt, when_ir) = *pick(REL_WHENS, &mut rng);
                let text = fill(
                    pick_tmpl(bank, "task_add_due", split, &mut rng),
                    &[("t", t), ("when", when_txt)],
                );
                (
                    text,
                    write(
                        schema,
                        "task.add",
                        [("title", sq(t)), ("due", format!("at('{when_ir}')"))],
                    )?,
                )
            }
        };
        push_with_ctx(
            &mut candidates,
            &mut rng,
            Slice::S7,
            wi,
            text,
            Some(prev_ask),
            Some(prev_stmt),
            prev_results,
            prev_val,
            TargetSpec::Fixed(target_ir),
            true,
            true,
            "mt2_topic_switch_reset",
        );
    }

    if is_train {
        training::extend(&mut candidates, &worlds, &mut rng, rc(85, 0));
    }
    for candidate in &mut candidates {
        writes::prepare(schema, &mut candidate.target_builder)
            .map_err(|error| format!("{}: {error}", candidate.tag))?;
    }

    rng.shuffle(&mut candidates[..baseline_cand_end]);
    rng.shuffle(&mut candidates[baseline_cand_end..]);

    let exclusions = Exclusions::new(forbidden_prompts);
    let engine = TurnEngine::compiled();
    let prefix = render_static_prefix();
    let mut records: Vec<DatasetRecord> = Vec::new();
    let mut record_tags: Vec<&'static str> = Vec::new();
    let mut seen_norm: BTreeSet<String> = BTreeSet::new();
    let mut seen_stems: BTreeSet<String> = BTreeSet::new();
    let mut seen_jaccard: Vec<BTreeSet<String>> = Vec::new();
    let mut seen_inv: std::collections::HashMap<String, Vec<usize>> =
        std::collections::HashMap::new();
    let mut accepted = BTreeMap::<_, usize>::new();
    let mut rejects: BTreeMap<String, usize> = BTreeMap::new();
    let mut typos_applied = 0usize;
    let mut typo_fallbacks = 0usize;

    let total_cands = candidates.len();
    let t_start = std::time::Instant::now();
    let mut smoke_seen: BTreeSet<String> = BTreeSet::new();
    let smoke_key = |c: &Candidate| -> String {
        match &c.target_builder {
            TargetSpec::Do { op, .. } => format!("do:{op}:{}", c.tag),
            TargetSpec::MultiDo(steps) => {
                let ops = steps.iter().map(|s| s.op).collect::<Vec<_>>().join("+");
                format!("mdo:{ops}:{}", c.tag)
            }
            TargetSpec::SelectMatch { table, .. } => format!("sel:{table}:{}", c.tag),
            TargetSpec::Fixed(_) => format!("fix:{}", c.tag),
        }
    };

    let log_progress = |ci: usize, acc: usize, typos: usize| {
        if ci > 0 && ci.is_multiple_of(1500) {
            eprintln!(
                "  split={} {ci}/{total_cands} acc={acc} typos={typos} elapsed={:.1}s",
                split.as_str(),
                t_start.elapsed().as_secs_f32(),
            );
        }
    };
    let eval_one = |cand: &Candidate,
                    clean_text: &str,
                    typo_text: &str,
                    tried_typo: bool,
                    typo_allowed: bool,
                    row_seed: u64|
     -> (Result<DatasetRecord, String>, usize, usize) {
        if tried_typo && typo_allowed {
            match evaluate_candidate(
                split,
                is_train,
                smoke,
                schema,
                engine,
                prefix,
                &worlds[cand.world_idx],
                cand,
                typo_text,
                row_seed,
            ) {
                Ok(r) => (Ok(r), 1, 0),
                Err(_) => (
                    evaluate_candidate(
                        split,
                        is_train,
                        smoke,
                        schema,
                        engine,
                        prefix,
                        &worlds[cand.world_idx],
                        cand,
                        clean_text,
                        row_seed,
                    ),
                    0,
                    1,
                ),
            }
        } else {
            (
                evaluate_candidate(
                    split,
                    is_train,
                    smoke,
                    schema,
                    engine,
                    prefix,
                    &worlds[cand.world_idx],
                    cand,
                    clean_text,
                    row_seed,
                ),
                0,
                0,
            )
        }
    };

    if smoke {
        for (ci, cand) in candidates.iter().enumerate() {
            let k = smoke_key(cand);
            if smoke_seen.contains(&k) {
                continue;
            }
            log_progress(ci, records.len(), typos_applied);
            let is_read_calc_chat = matches!(cand.target_builder, TargetSpec::SelectMatch { .. })
                || matches!(&cand.target_builder, TargetSpec::Fixed(s) if s.starts_with(SELECT_PREFIX) || s.starts_with("EVAL ") || s.starts_with("$1 = ") || s == "CHAT()")
                || cand.tag.starts_with("read_")
                || cand.tag.starts_with("eval_")
                || cand.tag == "chat"
                || cand.tag == "twin_read";
            let allow_short_read_q = (matches!(
                cand.target_builder,
                TargetSpec::SelectMatch { .. }
            ) || matches!(&cand.target_builder, TargetSpec::Fixed(s) if s.starts_with(SELECT_PREFIX)))
                && !cand.tag.starts_with("mt_")
                && !cand.tag.starts_with("followup_");
            let is_write = matches!(
                cand.target_builder,
                TargetSpec::Do { .. } | TargetSpec::MultiDo(_)
            ) || matches!(&cand.target_builder, TargetSpec::Fixed(s) if s.starts_with("do("));
            let keep_q = cand.tag == "contrast_question_free_vs_book";
            let clean_text = format_case_style(
                &cand.user_text,
                is_read_calc_chat,
                allow_short_read_q,
                is_write,
                keep_q,
                &mut rng,
            );
            if clean_text.trim().is_empty() {
                continue;
            }
            let (typo_text, tried_typo) = if cand.allow_typo && cand.slice != Slice::S10 {
                maybe_apply_typo(&clean_text, is_train, &mut rng)
            } else {
                (clean_text.clone(), false)
            };
            let norm_clean = normalize(&clean_text);
            let stem_clean = canonical_prompt_stem(&norm_clean);
            let jset_clean = jaccard_tokens(&norm_clean);
            if exclusions.matches(&norm_clean, &stem_clean, &jset_clean) {
                *rejects.entry("forbidden".to_owned()).or_insert(0) += 1;
                continue;
            }
            if !cand.allow_repeat_text {
                if seen_norm.contains(&norm_clean) || seen_stems.contains(&stem_clean) {
                    *rejects.entry("dup".to_owned()).or_insert(0) += 1;
                    continue;
                }
                let mut j_dup = false;
                if jset_clean.len() >= 4 {
                    let mut checked: BTreeSet<usize> = BTreeSet::new();
                    let mut sorted_toks: Vec<&String> = jset_clean.iter().collect();
                    sorted_toks.sort_by_key(|t| seen_inv.get(*t).map_or(0, Vec::len));
                    for tok in sorted_toks
                        .into_iter()
                        .take(jset_clean.len() * 15 / 100 + 1)
                    {
                        if let Some(list) = seen_inv.get(tok) {
                            for &si in list {
                                if checked.insert(si)
                                    && high_jaccard(&jset_clean, &seen_jaccard[si])
                                {
                                    j_dup = true;
                                    break;
                                }
                            }
                        }
                        if j_dup {
                            break;
                        }
                    }
                }
                if j_dup {
                    *rejects.entry("jaccard_dup".to_owned()).or_insert(0) += 1;
                    continue;
                }
            }
            let row_seed = rng.next_u64();
            let typo_allowed = if tried_typo {
                let norm_t = normalize(&typo_text);
                let stem_t = canonical_prompt_stem(&norm_t);
                let jset_t = jaccard_tokens(&norm_t);
                !exclusions.matches(&norm_t, &stem_t, &jset_t)
            } else {
                false
            };
            let (chosen, ty_inc, fb_inc) = eval_one(
                cand,
                &clean_text,
                &typo_text,
                tried_typo,
                typo_allowed,
                row_seed,
            );
            typos_applied += ty_inc;
            typo_fallbacks += fb_inc;
            let mut rec = match chosen {
                Ok(r) => r,
                Err(tag) => {
                    *rejects.entry(tag).or_insert(0) += 1;
                    continue;
                }
            };
            if !cand.allow_repeat_text {
                seen_norm.insert(norm_clean);
                if !stem_clean.is_empty() {
                    seen_stems.insert(stem_clean);
                }
                if jset_clean.len() >= 4 {
                    let si = seen_jaccard.len();
                    for tok in &jset_clean {
                        seen_inv.entry(tok.clone()).or_default().push(si);
                    }
                    seen_jaccard.push(jset_clean);
                }
            }
            rec.id = format!(
                "assist_{}_{}_{:05}",
                split.as_str(),
                rec.slice.as_str(),
                records.len() + 1
            );
            *accepted.entry(cand.tag).or_default() += 1;
            records.push(rec);
            record_tags.push(cand.tag);
            smoke_seen.insert(k);
        }
    } else {
        struct PreparedCand {
            cand_idx: usize,
            allow_repeat_text: bool,
            clean_text: String,
            typo_text: String,
            tried_typo: bool,
            typo_allowed: bool,
            norm_clean: String,
            stem_clean: String,
            jset_clean: BTreeSet<String>,
            row_seed: u64,
        }

        let world_locks: Vec<std::sync::Mutex<()>> = (0..worlds.len())
            .map(|_| std::sync::Mutex::new(()))
            .collect();
        let mut next_log = 1500usize;
        let mut cursor = 0usize;
        let mut batch: Vec<PreparedCand> = Vec::with_capacity(256);

        while cursor < total_cands {
            batch.clear();
            while cursor < total_cands && batch.len() < 256 {
                let cand = &candidates[cursor];
                let mut probe_rng = rng.clone();
                let is_read_calc_chat = matches!(
                    cand.target_builder,
                    TargetSpec::SelectMatch { .. }
                ) || matches!(&cand.target_builder, TargetSpec::Fixed(s) if s.starts_with(SELECT_PREFIX) || s.starts_with("EVAL ") || s.starts_with("$1 = ") || s == "CHAT()")
                    || cand.tag.starts_with("read_")
                    || cand.tag.starts_with("eval_")
                    || cand.tag == "chat"
                    || cand.tag == "twin_read";
                let allow_short_read_q = (matches!(
                    cand.target_builder,
                    TargetSpec::SelectMatch { .. }
                ) || matches!(&cand.target_builder, TargetSpec::Fixed(s) if s.starts_with(SELECT_PREFIX)))
                    && !cand.tag.starts_with("mt_")
                    && !cand.tag.starts_with("followup_");
                let is_write = matches!(
                    cand.target_builder,
                    TargetSpec::Do { .. } | TargetSpec::MultiDo(_)
                ) || matches!(&cand.target_builder, TargetSpec::Fixed(s) if s.starts_with("do("));
                let keep_q = cand.tag == "contrast_question_free_vs_book";
                let clean_text = format_case_style(
                    &cand.user_text,
                    is_read_calc_chat,
                    allow_short_read_q,
                    is_write,
                    keep_q,
                    &mut probe_rng,
                );
                if clean_text.trim().is_empty() {
                    rng = probe_rng;
                    cursor += 1;
                    continue;
                }
                let (typo_text, tried_typo) = if cand.allow_typo && cand.slice != Slice::S10 {
                    maybe_apply_typo(&clean_text, is_train, &mut probe_rng)
                } else {
                    (clean_text.clone(), false)
                };
                let norm_clean = normalize(&clean_text);
                let stem_clean = canonical_prompt_stem(&norm_clean);
                let jset_clean = jaccard_tokens(&norm_clean);
                if exclusions.matches(&norm_clean, &stem_clean, &jset_clean) {
                    rng = probe_rng;
                    *rejects.entry("forbidden".to_owned()).or_insert(0) += 1;
                    cursor += 1;
                    continue;
                }
                if !cand.allow_repeat_text {
                    if seen_norm.contains(&norm_clean) || seen_stems.contains(&stem_clean) {
                        rng = probe_rng;
                        *rejects.entry("dup".to_owned()).or_insert(0) += 1;
                        cursor += 1;
                        continue;
                    }
                    let mut j_dup = false;
                    if jset_clean.len() >= 4 {
                        let mut checked: BTreeSet<usize> = BTreeSet::new();
                        let mut sorted_toks: Vec<&String> = jset_clean.iter().collect();
                        sorted_toks.sort_by_key(|t| seen_inv.get(*t).map_or(0, Vec::len));
                        for tok in sorted_toks
                            .into_iter()
                            .take(jset_clean.len() * 15 / 100 + 1)
                        {
                            if let Some(list) = seen_inv.get(tok) {
                                for &si in list {
                                    if checked.insert(si)
                                        && high_jaccard(&jset_clean, &seen_jaccard[si])
                                    {
                                        j_dup = true;
                                        break;
                                    }
                                }
                            }
                            if j_dup {
                                break;
                            }
                        }
                    }
                    if j_dup {
                        rng = probe_rng;
                        *rejects.entry("jaccard_dup".to_owned()).or_insert(0) += 1;
                        cursor += 1;
                        continue;
                    }
                    let collides_in_batch = batch.iter().any(|p| {
                        !p.allow_repeat_text
                            && (p.norm_clean == norm_clean
                                || (!stem_clean.is_empty() && p.stem_clean == stem_clean)
                                || (jset_clean.len() >= 4
                                    && p.jset_clean.len() >= 4
                                    && high_jaccard(&jset_clean, &p.jset_clean)))
                    });
                    if collides_in_batch && !batch.is_empty() {
                        break;
                    }
                }
                let typo_allowed = if tried_typo {
                    let norm_t = normalize(&typo_text);
                    let stem_t = canonical_prompt_stem(&norm_t);
                    let jset_t = jaccard_tokens(&norm_t);
                    !exclusions.matches(&norm_t, &stem_t, &jset_t)
                } else {
                    false
                };
                rng = probe_rng;
                let row_seed = rng.next_u64();
                batch.push(PreparedCand {
                    cand_idx: cursor,
                    allow_repeat_text: cand.allow_repeat_text,
                    clean_text,
                    typo_text,
                    tried_typo,
                    typo_allowed,
                    norm_clean,
                    stem_clean,
                    jset_clean,
                    row_seed,
                });
                cursor += 1;
            }
            if batch.is_empty() {
                continue;
            }
            type EvalSlot = std::sync::Mutex<Option<(Result<DatasetRecord, String>, usize, usize)>>;
            let results: Vec<EvalSlot> = (0..batch.len())
                .map(|_| std::sync::Mutex::new(None))
                .collect();
            let next = std::sync::atomic::AtomicUsize::new(0);
            let workers = n_threads.min(batch.len());
            std::thread::scope(|s| {
                for _ in 0..workers {
                    s.spawn(|| {
                        loop {
                            let bi = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if bi >= batch.len() {
                                break;
                            }
                            let item = &batch[bi];
                            let cand = &candidates[item.cand_idx];
                            let _wg = world_locks[cand.world_idx].lock().unwrap();
                            let out = eval_one(
                                cand,
                                &item.clean_text,
                                &item.typo_text,
                                item.tried_typo,
                                item.typo_allowed,
                                item.row_seed,
                            );
                            *results[bi].lock().unwrap() = Some(out);
                        }
                    });
                }
            });
            for (item, slot) in batch.drain(..).zip(results.into_iter()) {
                if item.cand_idx >= next_log {
                    eprintln!(
                        "  split={} {}/{total_cands} acc={} typos={} elapsed={:.1}s",
                        split.as_str(),
                        item.cand_idx,
                        records.len(),
                        typos_applied,
                        t_start.elapsed().as_secs_f32(),
                    );
                    next_log = ((item.cand_idx / 1500) + 1) * 1500;
                }
                let (chosen, ty_inc, fb_inc) = slot.into_inner().unwrap().unwrap();
                typos_applied += ty_inc;
                typo_fallbacks += fb_inc;
                let mut rec = match chosen {
                    Ok(r) => r,
                    Err(tag) => {
                        *rejects.entry(tag).or_insert(0) += 1;
                        continue;
                    }
                };
                if !item.allow_repeat_text {
                    seen_norm.insert(item.norm_clean);
                    if !item.stem_clean.is_empty() {
                        seen_stems.insert(item.stem_clean);
                    }
                    if item.jset_clean.len() >= 4 {
                        let si = seen_jaccard.len();
                        for tok in &item.jset_clean {
                            seen_inv.entry(tok.clone()).or_default().push(si);
                        }
                        seen_jaccard.push(item.jset_clean);
                    }
                }
                rec.id = format!(
                    "assist_{}_{}_{:05}",
                    split.as_str(),
                    rec.slice.as_str(),
                    records.len() + 1
                );
                *accepted.entry(candidates[item.cand_idx].tag).or_default() += 1;
                records.push(rec);
                record_tags.push(candidates[item.cand_idx].tag);
            }
        }
    }

    let mut pair_counts: BTreeMap<String, usize> = BTreeMap::new();
    for pair_id in records
        .iter()
        .filter_map(|r| r.pair.as_deref().filter(|p| !p.is_empty()))
    {
        *pair_counts.entry(pair_id.to_owned()).or_default() += 1;
    }
    let mut kept_records = Vec::with_capacity(records.len());
    for (rec, tag) in records.into_iter().zip(record_tags) {
        let keep = rec
            .pair
            .as_deref()
            .filter(|p| !p.is_empty())
            .is_none_or(|p| pair_counts.get(p).copied() == Some(2));
        if keep {
            kept_records.push(rec);
        } else {
            if let Some(count) = accepted.get_mut(tag) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    accepted.remove(tag);
                }
            }
            *rejects.entry("incomplete_pair".to_owned()).or_insert(0) += 1;
        }
    }
    let mut records = kept_records;

    rng.shuffle(&mut records);
    for (idx, rec) in records.iter_mut().enumerate() {
        rec.id = format!(
            "assist_{}_{}_{:05}",
            split.as_str(),
            rec.slice.as_str(),
            idx + 1
        );
    }

    eprintln!(
        "datagen split={} accepted={} typos_applied={typos_applied} typo_fallbacks={typo_fallbacks} rejected={}",
        split.as_str(),
        records.len(),
        rejects.values().sum::<usize>()
    );
    if is_train {
        eprintln!("Training selections: {accepted:?}");
        eprintln!("Training rejections: {rejects:?}");
        if !smoke && !accepted.contains_key("chat_trivia_offline_boundary") {
            return Err("no offline abstention examples survived validation".to_owned());
        }
    }
    Ok(records)
}

#[allow(clippy::too_many_arguments)]
fn evaluate_candidate(
    split: Split,
    is_train: bool,
    smoke: bool,
    schema: &AssistSchema,
    engine: &TurnEngine,
    prefix: &str,
    world: &SeededWorld,
    cand: &Candidate,
    user_text: &str,
    row_seed: u64,
) -> Result<DatasetRecord, String> {
    let mut rng = SeededRng::new(row_seed);
    world
        .set_anchor(cand.anchor, cand.hour, cand.minute)
        .map_err(|e| format!("anchor:{e}"))?;

    let mut state = SessionState::default();
    if let Some(prev) = &cand.prev_stmt {
        state.prev_stmt = Some(prev.clone());
    }
    if !cand.prev_results.is_empty() {
        state.last_results = cand
            .prev_results
            .iter()
            .take(5)
            .enumerate()
            .map(|(idx, r)| EntityHandle {
                handle: if r.handle.starts_with("@r") {
                    r.handle.clone()
                } else {
                    format!("@r{}", idx + 1)
                },
                kind: r.kind.clone(),
                entity_id: r.entity_id.clone(),
                title: r.title.clone(),
                exact: true,
                last_committed: false,
                deleted: false,
            })
            .collect();
    }
    if let Some(val) = &cand.prev_val {
        state.last_scalar = Some(val.clone());
    }
    if let Some(prop) = &cand.pending_proposal {
        state.pending_proposal = Some(prop.clone());
    }
    if let Some((fk, ft)) = &cand.focus {
        state.focus_entity = Some(EntityHandle {
            handle: "it".to_owned(),
            kind: fk.clone(),
            entity_id: String::new(),
            title: ft.clone(),
            exact: true,
            last_committed: false,
            deleted: false,
        });
    }

    let raw_matches: Vec<VaultMatch> = if cand.image_card.is_some() {
        Vec::new()
    } else {
        world.ground_matches(user_text, &state)
    };

    if (cand.tag == "twin_read" || cand.tag == "twin_write")
        && !both_twins_visible(world, &raw_matches)
    {
        return Err("twin_not_both_visible".to_owned());
    }

    let temp_schema = if cand.extra_actions.is_empty() {
        std::borrow::Cow::Borrowed(schema)
    } else {
        std::borrow::Cow::Owned(schema.with_extra_actions(&cand.extra_actions))
    };

    let smoke = smoke && is_train;
    let try_matches = |cand_matches: &[VaultMatch], log_smoke: bool| -> Result<String, String> {
        let ir = resolve_target_ir(&cand.target_builder, cand_matches)
            .map_err(|e| format!("{}:{e}", cand.tag))?;
        let parsed = parse_statement(&ir).map_err(|_| format!("{}:parse_err", cand.tag))?;
        let parsed = if cand.slice != Slice::S11 {
            parsed.canonicalize()
        } else {
            parsed
        };
        let ir = parsed.to_string();
        if let Err(e) = validate_statement(&parsed, temp_schema.as_ref()) {
            if log_smoke {
                eprintln!(
                    "SMOKE_SCHEMA tag={} user={user_text:?} ir={ir:?} err={e}",
                    cand.tag
                );
            }
            return Err(format!("{}:schema_invalid", cand.tag));
        }
        if cand.slice != Slice::S11
            && !matches!(ir.as_str(), "MORE()" | "UNDO()" | "CANCEL()" | "CONFIRM()")
            && !cand.tag.starts_with("followup_focus")
        {
            let model = StaticModel { text: ir.clone() };
            let mut run_state = state.clone();
            let cached = CachingDoor {
                inner: &world.door,
                matches: cand_matches.to_vec(),
            };
            let outcome = engine
                .run_turn(
                    &model,
                    &cached,
                    &mut run_state,
                    user_text,
                    &cand.ocr_lines,
                    None,
                    &world.spec.tz,
                    CancelFlag::new(),
                    &mut |_| {},
                )
                .map_err(|_| format!("{}:runtime_err", cand.tag))?;
            let status = run_state
                .last_trace
                .as_ref()
                .and_then(|t| t.guard_status.as_deref());
            let (answered, pending_some, ans_text) = match outcome {
                TurnOutcome::Answered { pending, text, .. } => (true, pending.is_some(), text),
                TurnOutcome::Refused { detail, .. } => (false, false, detail),
            };
            if !answered {
                if log_smoke {
                    eprintln!(
                        "SMOKE_REFUSED tag={} user={user_text:?} ir={ir:?} ans={ans_text:?}",
                        cand.tag
                    );
                }
                return Err(format!("{}:refused", cand.tag));
            }
            if !guard_ok(is_train, cand.tag, &ir, status, pending_some) {
                if log_smoke {
                    eprintln!(
                        "SMOKE_REJECT tag={} status={status:?} p={pending_some} user={user_text:?} ir={ir:?} ans={ans_text:?}",
                        cand.tag
                    );
                }
                return Err(format!(
                    "{}:guard:{}:p={pending_some}",
                    cand.tag,
                    status.unwrap_or("none")
                ));
            }
        }
        Ok(ir)
    };

    let dropout_target: Option<(&str, &str, &str)> = if is_train {
        match &cand.target_builder {
            TargetSpec::Do { args, .. } if rng.gen_range(100) < 37 => {
                args.iter().find_map(|a| match a {
                    ArgSpec::EntityRef {
                        kind,
                        item,
                        fallback_name: Some(_),
                        ..
                    } => Some((*kind, item.id.as_str(), item.title.as_str())),
                    ArgSpec::ListRef { kind, item, .. } => {
                        Some((*kind, item.id.as_str(), item.title.as_str()))
                    }
                    ArgSpec::Raw(_, _)
                    | ArgSpec::Measured(..)
                    | ArgSpec::EntityRef {
                        fallback_name: None,
                        ..
                    } => None,
                })
            }
            TargetSpec::SelectMatch {
                kind,
                item,
                fallback_ref_in_text: Some(_),
                ..
            } if rng.gen_range(100) < 25 => Some((*kind, item.id.as_str(), item.title.as_str())),
            _ => None,
        }
    } else {
        None
    };

    let (mut matches, mut target_ir) = if let Some((dkind, did, dtitle)) = dropout_target {
        let mut kept: Vec<VaultMatch> = raw_matches
            .iter()
            .filter(|m| {
                let kind_ok = m.kind == dkind;
                let id_ok = if !m.entity_id.is_empty() && !did.is_empty() {
                    m.entity_id == did
                } else {
                    m.title.eq_ignore_ascii_case(dtitle)
                };
                !(kind_ok && id_ok)
            })
            .cloned()
            .collect();
        if kept.len() < raw_matches.len() {
            for (idx, m) in kept.iter_mut().enumerate() {
                m.handle = format!("@m{}", idx + 1);
            }
            if let Ok(ir_drop) = try_matches(&kept, false) {
                let today_line = format_today_line(cand.anchor);
                let router_user_text = canonicalize_router_input(user_text);
                let check_prompt = render_dynamic_prompt(&PromptContext {
                    today_line: &today_line,
                    prev_ask: cand.prev_ask.as_deref(),
                    prev_stmt: cand.prev_stmt.as_deref(),
                    prev_results: &cand.prev_results,
                    prev_val: cand.prev_val.as_deref(),
                    focus: cand.focus.as_ref().map(|(k, t)| (k.as_str(), t.as_str())),
                    pending: cand.pending.as_deref(),
                    undo: cand.undo.as_deref(),
                    extra_actions: &cand.extra_actions,
                    matches: &kept,
                    ocr_lines: &cand.ocr_lines,
                    user_text: &router_user_text,
                    image: cand.image_card.is_some(),
                });
                let parsed_drop = parse_statement(&ir_drop).ok();
                let grounded_ok = cand.image_card.is_some()
                    || parsed_drop
                        .as_ref()
                        .is_some_and(|p| crate::find_ungrounded_ref(p, &check_prompt).is_none());
                if grounded_ok {
                    (kept, ir_drop)
                } else {
                    let ir_full = try_matches(&raw_matches, smoke)?;
                    (raw_matches, ir_full)
                }
            } else {
                let ir_full = try_matches(&raw_matches, smoke)?;
                (raw_matches, ir_full)
            }
        } else {
            let ir_full = try_matches(&raw_matches, smoke)?;
            (raw_matches, ir_full)
        }
    } else {
        let ir_full = try_matches(&raw_matches, smoke)?;
        (raw_matches, ir_full)
    };
    if is_train
        && matches.len() >= 4
        && !matches!(
            cand.tag,
            "twin_read" | "twin_write" | "ambiguous_payment_edit" | "ambiguous_event_cancel"
        )
        && target_ir != "CLARIFY()"
        && rng.gen_range(100) < 48
    {
        let mut ref_indices = BTreeSet::new();
        let ir_bytes = target_ir.as_bytes();
        let mut pos = 0;
        while pos < ir_bytes.len() {
            if ir_bytes[pos] == b'@'
                && pos + 2 < ir_bytes.len()
                && ir_bytes[pos + 1] == b'm'
                && ir_bytes[pos + 2].is_ascii_digit()
            {
                let mut end = pos + 3;
                while end < ir_bytes.len() && ir_bytes[end].is_ascii_digit() {
                    end += 1;
                }
                if let Ok(num) = target_ir[pos + 2..end].parse::<usize>()
                    && num >= 1
                    && num <= matches.len()
                {
                    ref_indices.insert(num - 1);
                }
                pos = end;
            } else {
                pos += 1;
            }
        }
        let keep_len = (*pick(&[1usize, 2, 2, 3, 3, 4, 4, 5, 5, 6], &mut rng))
            .max(ref_indices.len())
            .min(matches.len());
        if keep_len < matches.len() {
            let mut keep = ref_indices;
            for idx in 0..matches.len() {
                if keep.len() == keep_len {
                    break;
                }
                keep.insert(idx);
            }
            let mut remap = BTreeMap::new();
            let mut trimmed = Vec::with_capacity(keep_len);
            for (new_idx, old_idx) in keep.into_iter().enumerate() {
                let mut m = matches[old_idx].clone();
                let new_h = format!("@m{}", new_idx + 1);
                remap.insert(m.handle.clone(), new_h.clone());
                m.handle = new_h;
                trimmed.push(m);
            }
            matches = trimmed;
            target_ir = remap_match_handles(&target_ir, &remap);
        }
    }
    if is_train && matches.len() >= 2 {
        let old_handles: Vec<String> = matches.iter().map(|m| m.handle.clone()).collect();
        let mut perm: Vec<usize> = (0..matches.len()).collect();
        rng.shuffle(&mut perm);
        let mut remap = BTreeMap::new();
        let mut reordered = Vec::with_capacity(matches.len());
        for (new_idx, old_idx) in perm.into_iter().enumerate() {
            let mut m = matches[old_idx].clone();
            let new_h = format!("@m{}", new_idx + 1);
            remap.insert(old_handles[old_idx].clone(), new_h.clone());
            m.handle = new_h;
            reordered.push(m);
        }
        matches = reordered;
        target_ir = remap_match_handles(&target_ir, &remap);
    }

    let parsed =
        parse_statement(&target_ir).map_err(|_| format!("{}:post_perm_parse", cand.tag))?;
    let parsed = if cand.slice != Slice::S11 {
        parsed.canonicalize()
    } else {
        parsed
    };
    let target_ir = parsed.to_string();
    if validate_statement(&parsed, temp_schema.as_ref()).is_err() {
        return Err(format!("{}:post_perm_schema", cand.tag));
    }

    let lexed = LexedTurn::extract(user_text, &cand.ocr_lines, cand.prev_stmt.as_deref());
    let grammar = compile_gbnf_with_prev(
        schema,
        &lexed,
        &cand.extra_actions,
        cand.focus.as_ref().map(|(k, _)| k.as_str()),
        &matches,
        &cand.prev_results,
        cand.prev_val.is_some(),
    );
    if !gbnf_accepts(&grammar, &target_ir) {
        if smoke {
            eprintln!(
                "SMOKE_GBNF tag={} user={user_text:?} ir={target_ir:?}",
                cand.tag
            );
        }
        return Err(format!("{}:gbnf_reject", cand.tag));
    }

    let today_line = format_today_line(cand.anchor);
    let router_user_text = canonicalize_router_input(user_text);
    let mut dyn_prompt = render_dynamic_prompt(&PromptContext {
        today_line: &today_line,
        prev_ask: cand.prev_ask.as_deref(),
        prev_stmt: cand.prev_stmt.as_deref(),
        prev_results: &cand.prev_results,
        prev_val: cand.prev_val.as_deref(),
        focus: cand.focus.as_ref().map(|(k, t)| (k.as_str(), t.as_str())),
        pending: cand.pending.as_deref(),
        undo: cand.undo.as_deref(),
        extra_actions: &cand.extra_actions,
        matches: &matches,
        ocr_lines: &cand.ocr_lines,
        user_text: &router_user_text,
        image: cand.image_card.is_some(),
    });
    if cand.image_card.is_some() {
        let Some(body) = dyn_prompt.strip_prefix("<|im_start|>user\n<__media__>") else {
            return Err("vision_prefix".to_owned());
        };
        dyn_prompt = format!("<|im_start|>user\n<|vision_start|><|image_pad|><|vision_end|>{body}");
    }
    let prompt = format!("{prefix}{dyn_prompt}");

    if cand.image_card.is_none() && crate::find_ungrounded_ref(&parsed, &prompt).is_some() {
        return Err(format!("{}:ungrounded_ref", cand.tag));
    }

    let render =
        render_weighted_tokens(&prompt, &target_ir).map_err(|_| "tokenize_err".to_owned())?;
    if render.input_ids.len() > 3584 {
        return Err("too_long".to_owned());
    }

    let image_png = cand.image_card.as_ref().map(|(kind, label)| {
        let bytes = render_synthetic_card_png_bytes(*kind, label, &cand.ocr_lines)
            .expect("synthetic card png");
        base64::engine::general_purpose::STANDARD.encode(bytes)
    });

    Ok(DatasetRecord {
        id: String::new(),
        split,
        slice: cand.slice,
        pair: cand.pair.clone(),
        image_png,
        grammar,
        user_text: user_text.trim().to_owned(),
        prompt,
        target_ir,
        render,
    })
}
