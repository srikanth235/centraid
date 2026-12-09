//! THE MODEL'S KINDS: the words the assistant says things on, and how each reads from the vault.
//!
//! [`crate::KINDS`] says what a kind owes a member; this says what the model may call it, which
//! of its fields a question can name, and what it is linked to. A chat kind is usually a vault
//! entity kind (a `note`, a `transaction`), and sometimes a table that is none (a `daily figure`,
//! a `budget`, a `rule`). Each [`ActionDecl`](crate::ActionDecl)'s `Say` names its kinds here.

/// A table and a column: where a value is read from.
pub type Source = (&'static str, &'static str);

/// One model-facing field of a kind.
#[derive(Debug, Clone, Copy)]
pub struct ChatField {
    pub name: &'static str,
    /// `text`, `number`, `money`, `enum`, `bool` or `date`.
    pub kind: &'static str,
    pub source: Source,
    pub unit: Option<&'static str>,
    /// `(the model's word, the vault's value)` for an enum.
    pub values: &'static [(&'static str, &'static str)],
}

/// A link from one kind to another, and the vault relation it travels.
#[derive(Debug, Clone, Copy)]
pub struct ChatLink {
    pub kind: &'static str,
    pub label: &'static str,
    /// `attendee`, `about`, `subtask`, `list_column`, `entry`, `folder_column`, `with` or `depicts`.
    pub via: &'static str,
}

/// A kind the assistant can name: a person, a task, a note.
#[derive(Debug, Clone, Copy)]
pub struct ChatKind {
    pub app: &'static str,
    pub id: &'static str,
    pub name: &'static str,
    pub plural: &'static str,
    /// The vault kind whose entities its rows are, or the table that holds them.
    pub entity: &'static str,
    pub table: &'static str,
    pub pk: &'static str,
    pub name_source: Source,
    pub date: Option<(&'static str, Source)>,
    pub fields: &'static [ChatField],
    pub links: &'static [ChatLink],
    pub trash: bool,
    pub container: bool,
    pub writable: bool,
    /// The full-text domain whose hits are this kind's rows, when the kind is searchable.
    pub search: Option<&'static str>,
}

/// The kinds the model names, in the order the kind card lists them.
pub const KINDS: &[ChatKind] = &[
    ChatKind {
        app: "people",
        id: "person",
        name: "person",
        plural: "people",
        entity: "person",
        table: "person",
        pk: "id",
        name_source: ("entity", "title"),
        date: Some(("last contacted", ("touch", "starts"))),
        fields: &[
            ChatField {
                name: "role",
                kind: "text",
                source: ("person", "role"),
                unit: None,
                values: &[],
            },
            ChatField {
                name: "nickname",
                kind: "text",
                source: ("person", "nickname"),
                unit: None,
                values: &[],
            },
            ChatField {
                name: "met",
                kind: "text",
                source: ("person", "met"),
                unit: None,
                values: &[],
            },
            ChatField {
                name: "cadence",
                kind: "number",
                source: ("person", "cadence_days"),
                unit: Some("days"),
                values: &[],
            },
            ChatField {
                name: "starred",
                kind: "bool",
                source: ("entity", "starred_at"),
                unit: None,
                values: &[],
            },
        ],
        links: &[
            ChatLink {
                kind: "event",
                label: "events",
                via: "attendee",
            },
            ChatLink {
                kind: "task",
                label: "tasks",
                via: "about",
            },
            ChatLink {
                kind: "note",
                label: "notes",
                via: "about",
            },
        ],
        trash: true,
        container: false,
        writable: true,
        search: None,
    },
    ChatKind {
        app: "calendar",
        id: "event",
        name: "event",
        plural: "events",
        entity: "event",
        table: "event",
        pk: "id",
        name_source: ("entity", "title"),
        date: Some(("start", ("event", "starts"))),
        fields: &[
            ChatField {
                name: "status",
                kind: "enum",
                source: ("event", "status"),
                unit: None,
                values: &[
                    ("confirmed", "confirmed"),
                    ("tentative", "tentative"),
                    ("cancelled", "cancelled"),
                ],
            },
            ChatField {
                name: "duration",
                kind: "number",
                source: ("event", "ends"),
                unit: Some("min"),
                values: &[],
            },
            ChatField {
                name: "description",
                kind: "text",
                source: ("event", "description"),
                unit: None,
                values: &[],
            },
        ],
        links: &[ChatLink {
            kind: "person",
            label: "people",
            via: "attendee",
        }],
        trash: true,
        container: false,
        writable: true,
        search: None,
    },
    ChatKind {
        app: "reminders",
        id: "task",
        name: "task",
        plural: "tasks",
        entity: "task",
        table: "task",
        pk: "id",
        name_source: ("entity", "title"),
        date: Some(("due", ("task", "due"))),
        fields: &[
            ChatField {
                name: "status",
                kind: "enum",
                source: ("task", "status"),
                unit: None,
                values: &[
                    ("open", "open"),
                    ("completed", "done"),
                    ("cancelled", "cancelled"),
                ],
            },
            ChatField {
                name: "priority",
                kind: "number",
                source: ("task", "priority"),
                unit: Some("0 to 9"),
                values: &[],
            },
            ChatField {
                name: "completed",
                kind: "date",
                source: ("task", "done_at"),
                unit: None,
                values: &[],
            },
            ChatField {
                name: "description",
                kind: "text",
                source: ("task", "description"),
                unit: None,
                values: &[],
            },
            ChatField {
                name: "starred",
                kind: "bool",
                source: ("entity", "starred_at"),
                unit: None,
                values: &[],
            },
        ],
        links: &[
            ChatLink {
                kind: "task",
                label: "subtasks",
                via: "subtask",
            },
            ChatLink {
                kind: "person",
                label: "people",
                via: "about",
            },
            ChatLink {
                kind: "list",
                label: "list",
                via: "list_column",
            },
        ],
        trash: true,
        container: false,
        writable: true,
        search: None,
    },
    ChatKind {
        app: "notes",
        id: "note",
        name: "note",
        plural: "notes",
        entity: "note",
        table: "note",
        pk: "id",
        name_source: ("entity", "title"),
        date: Some(("created", ("entity", "created_at"))),
        fields: &[
            ChatField {
                name: "body",
                kind: "text",
                source: ("note", "body"),
                unit: None,
                values: &[],
            },
            ChatField {
                name: "starred",
                kind: "bool",
                source: ("entity", "starred_at"),
                unit: None,
                values: &[],
            },
        ],
        links: &[
            ChatLink {
                kind: "notebook",
                label: "notebook",
                via: "entry",
            },
            ChatLink {
                kind: "person",
                label: "people",
                via: "about",
            },
        ],
        trash: true,
        container: false,
        writable: true,
        search: None,
    },
    ChatKind {
        app: "docs",
        id: "document",
        name: "document",
        plural: "documents",
        entity: "document",
        table: "document",
        pk: "id",
        name_source: ("entity", "title"),
        date: Some(("created", ("entity", "created_at"))),
        fields: &[ChatField {
            name: "starred",
            kind: "bool",
            source: ("entity", "starred_at"),
            unit: None,
            values: &[],
        }],
        links: &[ChatLink {
            kind: "folder",
            label: "folder",
            via: "folder_column",
        }],
        trash: true,
        container: false,
        writable: true,
        search: None,
    },
    ChatKind {
        app: "photos",
        id: "photo",
        name: "photo",
        plural: "photos",
        entity: "photo",
        table: "photo",
        pk: "id",
        name_source: ("entity", "title"),
        date: Some(("taken", ("photo", "taken_at"))),
        fields: &[ChatField {
            name: "starred",
            kind: "bool",
            source: ("entity", "starred_at"),
            unit: None,
            values: &[],
        }],
        links: &[ChatLink {
            kind: "album",
            label: "albums",
            via: "entry",
        }],
        trash: true,
        container: false,
        writable: true,
        search: None,
    },
    ChatKind {
        app: "photos",
        id: "album",
        name: "album",
        plural: "albums",
        entity: "album",
        table: "container",
        pk: "id",
        name_source: ("entity", "title"),
        date: None,
        fields: &[],
        links: &[ChatLink {
            kind: "photo",
            label: "photos",
            via: "entry",
        }],
        trash: false,
        container: true,
        writable: true,
        search: None,
    },
    ChatKind {
        app: "locker",
        id: "locker_item",
        name: "locker item",
        plural: "locker items",
        entity: "locker_item",
        table: "locker_item",
        pk: "id",
        name_source: ("entity", "title"),
        date: None,
        fields: &[
            ChatField {
                name: "type",
                kind: "enum",
                source: ("locker_item", "type"),
                unit: None,
                values: &[
                    ("login", "login"),
                    ("card", "card"),
                    ("note", "note"),
                    ("identity", "identity"),
                    ("wifi", "wifi"),
                    ("password", "password"),
                    ("ssh_key", "ssh_key"),
                    ("api_credential", "api_credential"),
                    ("passport", "passport"),
                    ("bank_account", "bank_account"),
                    ("driving_licence", "driving_licence"),
                    ("software_licence", "software_licence"),
                    ("crypto_wallet", "crypto_wallet"),
                    ("membership", "membership"),
                    ("document", "document"),
                ],
            },
            ChatField {
                name: "username",
                kind: "text",
                source: ("locker_item_field", "value_text"),
                unit: None,
                values: &[],
            },
            ChatField {
                name: "url",
                kind: "text",
                source: ("locker_item_field", "value_text"),
                unit: None,
                values: &[],
            },
            ChatField {
                name: "notes",
                kind: "text",
                source: ("locker_item_field", "value_text"),
                unit: None,
                values: &[],
            },
            ChatField {
                name: "starred",
                kind: "bool",
                source: ("entity", "starred_at"),
                unit: None,
                values: &[],
            },
        ],
        links: &[],
        trash: true,
        container: false,
        writable: true,
        search: None,
    },
    ChatKind {
        app: "notes",
        id: "notebook",
        name: "notebook",
        plural: "notebooks",
        entity: "notebook",
        table: "container",
        pk: "id",
        name_source: ("entity", "title"),
        date: None,
        fields: &[],
        links: &[ChatLink {
            kind: "note",
            label: "notes",
            via: "entry",
        }],
        trash: false,
        container: true,
        writable: true,
        search: None,
    },
    ChatKind {
        app: "docs",
        id: "folder",
        name: "folder",
        plural: "folders",
        entity: "folder",
        table: "container",
        pk: "id",
        name_source: ("entity", "title"),
        date: None,
        fields: &[],
        links: &[ChatLink {
            kind: "document",
            label: "documents",
            via: "folder_column",
        }],
        trash: false,
        container: true,
        writable: true,
        search: None,
    },
    ChatKind {
        app: "reminders",
        id: "list",
        name: "list",
        plural: "lists",
        entity: "task_list",
        table: "container",
        pk: "id",
        name_source: ("entity", "title"),
        date: None,
        fields: &[ChatField {
            name: "area",
            kind: "text",
            source: ("entity", "parent_id"),
            unit: None,
            values: &[],
        }],
        links: &[ChatLink {
            kind: "task",
            label: "tasks",
            via: "list_column",
        }],
        trash: false,
        container: true,
        writable: true,
        search: None,
    },
    ChatKind {
        app: "money",
        id: "transaction",
        name: "transaction",
        plural: "transactions",
        entity: "txn",
        table: "txn",
        pk: "id",
        name_source: ("entity", "title"),
        date: Some(("posted", ("txn", "posted_on"))),
        fields: &[
            ChatField {
                name: "amount",
                kind: "money",
                source: ("txn", "amount_minor"),
                unit: None,
                values: &[],
            },
            ChatField {
                name: "account",
                kind: "text",
                source: ("txn", "account_id"),
                unit: None,
                values: &[],
            },
            ChatField {
                name: "category",
                kind: "text",
                source: ("txn_split", "category_id"),
                unit: None,
                values: &[],
            },
            ChatField {
                name: "transfer",
                kind: "text",
                source: ("transfer", "inflow_id"),
                unit: None,
                values: &[],
            },
            ChatField {
                name: "status",
                kind: "enum",
                source: ("txn", "status"),
                unit: None,
                values: &[("pending", "pending"), ("posted", "posted")],
            },
        ],
        links: &[],
        trash: false,
        container: false,
        writable: true,
        search: None,
    },
    ChatKind {
        app: "health",
        id: "daily_figure",
        name: "daily figure",
        plural: "daily figures",
        entity: "measurement",
        table: "measurement",
        pk: "day",
        name_source: ("measurement", "metric"),
        date: Some(("day", ("measurement", "day"))),
        fields: &[
            ChatField {
                name: "metric",
                kind: "enum",
                source: ("measurement", "metric"),
                unit: None,
                values: &[
                    ("steps", "steps"),
                    ("active_energy_kcal", "active_energy_kcal"),
                    ("exercise_min", "exercise_min"),
                    ("sleep_min", "sleep_min"),
                    ("resting_hr_bpm", "resting_hr_bpm"),
                    ("weight_kg", "weight_kg"),
                ],
            },
            ChatField {
                name: "value",
                kind: "number",
                source: ("measurement", "value"),
                unit: None,
                values: &[],
            },
        ],
        links: &[],
        trash: false,
        container: false,
        writable: true,
        search: None,
    },
    ChatKind {
        app: "health",
        id: "workout",
        name: "workout",
        plural: "workouts",
        entity: "workout",
        table: "workout",
        pk: "id",
        name_source: ("entity", "title"),
        date: Some(("start", ("workout", "starts"))),
        fields: &[
            ChatField {
                name: "moving",
                kind: "number",
                source: ("workout", "moving_s"),
                unit: Some("s"),
                values: &[],
            },
            ChatField {
                name: "distance",
                kind: "number",
                source: ("workout", "distance_m"),
                unit: Some("m"),
                values: &[],
            },
            ChatField {
                name: "energy",
                kind: "number",
                source: ("workout", "energy_kcal"),
                unit: Some("kcal"),
                values: &[],
            },
            ChatField {
                name: "heart_rate",
                kind: "number",
                source: ("workout", "heart_bpm"),
                unit: Some("bpm"),
                values: &[],
            },
            ChatField {
                name: "climb",
                kind: "number",
                source: ("workout", "climb_m"),
                unit: Some("m"),
                values: &[],
            },
        ],
        links: &[],
        trash: true,
        container: false,
        writable: true,
        search: None,
    },
    ChatKind {
        app: "money",
        id: "account",
        name: "account",
        plural: "accounts",
        entity: "account",
        table: "account",
        pk: "id",
        name_source: ("entity", "title"),
        date: None,
        fields: &[
            ChatField {
                name: "type",
                kind: "enum",
                source: ("account", "type"),
                unit: None,
                values: &[
                    ("checking", "checking"),
                    ("savings", "savings"),
                    ("credit_card", "credit_card"),
                    ("cash", "cash"),
                    ("loan", "loan"),
                    ("investment", "investment"),
                    ("asset", "asset"),
                ],
            },
            ChatField {
                name: "currency",
                kind: "text",
                source: ("account", "currency"),
                unit: None,
                values: &[],
            },
            ChatField {
                name: "opening",
                kind: "money",
                source: ("account", "opening_minor"),
                unit: None,
                values: &[],
            },
            ChatField {
                name: "opening_on",
                kind: "text",
                source: ("account", "opening_on"),
                unit: None,
                values: &[],
            },
            ChatField {
                name: "on_budget",
                kind: "bool",
                source: ("account", "on_budget"),
                unit: None,
                values: &[],
            },
        ],
        links: &[],
        trash: false,
        container: false,
        writable: true,
        search: None,
    },
    ChatKind {
        app: "money",
        id: "category",
        name: "category",
        plural: "categories",
        entity: "category",
        table: "concept",
        pk: "id",
        name_source: ("entity", "title"),
        date: None,
        fields: &[
            ChatField {
                name: "key",
                kind: "text",
                source: ("concept", "key"),
                unit: None,
                values: &[],
            },
            ChatField {
                name: "group",
                kind: "text",
                source: ("entity", "parent_id"),
                unit: None,
                values: &[],
            },
        ],
        links: &[],
        trash: false,
        container: false,
        writable: true,
        search: None,
    },
    ChatKind {
        app: "money",
        id: "budget",
        name: "budget",
        plural: "budgets",
        entity: "budget",
        table: "budget",
        pk: "category_id",
        name_source: ("budget", "category_id"),
        date: Some(("month", ("budget", "month"))),
        fields: &[
            ChatField {
                name: "amount",
                kind: "money",
                source: ("budget", "amount_minor"),
                unit: None,
                values: &[],
            },
            ChatField {
                name: "carry",
                kind: "bool",
                source: ("budget", "carry"),
                unit: None,
                values: &[],
            },
        ],
        links: &[],
        trash: false,
        container: false,
        writable: true,
        search: None,
    },
    ChatKind {
        app: "money",
        id: "rule",
        name: "rule",
        plural: "rules",
        entity: "rule",
        table: "rule",
        pk: "id",
        name_source: ("rule", "match_text"),
        date: Some(("created", ("rule", "created_at"))),
        fields: &[
            ChatField {
                name: "category",
                kind: "text",
                source: ("rule", "category_id"),
                unit: None,
                values: &[],
            },
            ChatField {
                name: "position",
                kind: "number",
                source: ("rule", "position"),
                unit: None,
                values: &[],
            },
        ],
        links: &[],
        trash: false,
        container: false,
        writable: true,
        search: None,
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnumCue {
    pub value: &'static str,
    pub cues: &'static [&'static str],
}

pub const ENUM_CUES: &[(&str, &str, &[EnumCue])] = &[
    (
        "touch",
        "kind",
        &[
            EnumCue {
                value: "in_person",
                cues: &["coffee", "lunch", "dinner", "met"],
            },
            EnumCue {
                value: "call",
                cues: &["called", "phone", "spoke"],
            },
            EnumCue {
                value: "message",
                cues: &["texted", "dm", "emailed"],
            },
            EnumCue {
                value: "video",
                cues: &["zoom", "facetime", "video"],
            },
        ],
    ),
    (
        "task",
        "status",
        &[
            EnumCue {
                value: "open",
                cues: &["todo", "pending", "remaining"],
            },
            EnumCue {
                value: "completed",
                cues: &["done", "finished", "checked"],
            },
            EnumCue {
                value: "cancelled",
                cues: &["dropped", "skipped"],
            },
        ],
    ),
    (
        "event",
        "status",
        &[
            EnumCue {
                value: "confirmed",
                cues: &["booked", "scheduled"],
            },
            EnumCue {
                value: "tentative",
                cues: &["maybe", "hold"],
            },
            EnumCue {
                value: "cancelled",
                cues: &["called off", "canceled"],
            },
        ],
    ),
    (
        "transaction",
        "kind",
        &[
            EnumCue {
                value: "expense",
                cues: &["spent", "paid", "bought"],
            },
            EnumCue {
                value: "income",
                cues: &["earned", "salary", "received"],
            },
            EnumCue {
                value: "transfer",
                cues: &["moved", "transferred"],
            },
        ],
    ),
    (
        "flag",
        "flag",
        &[
            EnumCue {
                value: "starred",
                cues: &["star", "favorite"],
            },
            EnumCue {
                value: "archived",
                cues: &["archive", "hide"],
            },
        ],
    ),
];

/// Member-facing phrases that distinguish common intents whose command names use different words.
/// These supplement schema-derived retrieval and are never emitted as actions or values.
pub const OPERATION_CUES: &[(&str, &[&str])] = &[
    (
        "task.add",
        &[
            "remind me",
            "set a reminder",
            "add a reminder",
            "to do",
            "todo",
            "dont let me forget",
            "don't let me forget",
            "dont forget",
            "don't forget",
            "gotta",
            "need to",
            "make a task",
            "add a task",
            "to my tasks",
        ],
    ),
    (
        "task.complete",
        &[
            "mark complete",
            "mark done",
            "check off",
            "finished the task",
            "finished",
            "done with",
        ],
    ),
    ("task.reopen", &["reopen", "mark incomplete", "uncheck"]),
    (
        "task",
        &[
            "my reminders",
            "my tasks",
            "to do list",
            "what is due",
            "what's due",
            "whats due",
            "on my plate",
            "overdue",
            "open tasks",
        ],
    ),
    (
        "event.propose",
        &[
            "schedule a meeting",
            "book a meeting",
            "add an event",
            "calendar appointment",
            "schedule",
            "book a",
            "on my calendar",
            "to my calendar",
        ],
    ),
    ("event.add_guest", &["invite", "add a guest"]),
    (
        "event",
        &[
            "my calendar",
            "my schedule",
            "my meetings",
            "my appointments",
            "agenda",
            "what do i have",
            "am i free",
            "any events",
            "any meetings",
            "upcoming appointments",
        ],
    ),
    (
        "person.add",
        &[
            "add a contact",
            "new contact",
            "save this contact",
            "contact for",
        ],
    ),
    (
        "person.add_note",
        &["note on", "note about", "add a note on", "add a note about"],
    ),
    (
        "person",
        &["my contacts", "address book", "starred contacts"],
    ),
    (
        "touch.log",
        &["had coffee", "had lunch", "had dinner", "called", "texted"],
    ),
    (
        "note.create",
        &[
            "take a note",
            "write a note",
            "make a note",
            "jot down",
            "jot this down",
            "start a note",
            "quick note",
            "as a note",
        ],
    ),
    (
        "note",
        &[
            "my notes",
            "find a note",
            "what did i jot down",
            "what did i write",
            "summarize my notes",
            "what's in my",
            "whats in my",
        ],
    ),
    (
        "container.create",
        &[
            "create an album",
            "new album",
            "create a notebook",
            "new notebook",
            "create a folder",
            "new folder",
            "create a list",
            "new list",
        ],
    ),
    (
        "txn.add",
        &[
            "i spent",
            "i paid",
            "log an expense",
            "record a purchase",
            "blew",
            "spent",
            "paid",
            "dropped",
            "this receipt",
        ],
    ),
    (
        "transaction",
        &[
            "my spending",
            "my expenses",
            "how much did i spend",
            "my transactions",
            "total",
        ],
    ),
    (
        "workout.log",
        &[
            "i ran",
            "i cycled",
            "log a workout",
            "record a workout",
            "logged a",
            "workout",
        ],
    ),
    ("flag.set/starred", &["star it", "star my", "favorite"]),
    ("photo", &["my pictures", "my photos"]),
    (
        "document",
        &["my files", "my documents", "pull up", "doc", "docs"],
    ),
    ("locker.wall", &["bank login", "login", "wifi password"]),
];

#[must_use]
pub fn operation_cues(op: &str) -> &'static [&'static str] {
    OPERATION_CUES
        .iter()
        .find(|(name, _)| *name == op)
        .map_or(&[], |(_, cues)| *cues)
}

pub const STRUCTURAL_SIBLINGS: &[(&str, &[&str])] = &[
    (
        "person",
        &["person.add_note", "tag.add", "flag.set/starred"],
    ),
    ("event", &["event.add_guest", "reminder.add", "tag.add"]),
    ("task", &["tag.add", "flag.set/starred"]),
    ("note", &["tag.add", "flag.set/starred"]),
    ("document", &["tag.add", "flag.set/starred"]),
    ("photo", &["tag.add", "flag.set/starred"]),
    ("transaction", &["tag.add", "flag.set/starred"]),
    ("touch", &["person.add_note", "tag.add"]),
];

#[must_use]
pub fn enum_cues_for(kind: &str, field: &str) -> &'static [EnumCue] {
    ENUM_CUES
        .iter()
        .find(|(k, f, _)| *k == kind && *f == field)
        .map_or(&[], |(_, _, cues)| *cues)
}

#[must_use]
pub fn siblings_for_kind(kind: &str) -> &'static [&'static str] {
    STRUCTURAL_SIBLINGS
        .iter()
        .find(|(k, _)| *k == kind)
        .map_or(&[], |(_, siblings)| *siblings)
}
