//! THE METADATA TABLE — the one source of truth (SPEC §1.7).
//!
//! Its kind and verb rows are not written here: `crates/assist/build.rs` generates `Kind`, `Verb`,
//! `KINDS` and `VERBS` (and the declared-only `DECLARED_KINDS`, `DECLARED_VERBS`) from the app
//! manifests and `contracts/assist/verbs.json` ([#1135](https://github.com/srikanth235/centraid/issues/1135)).
//! What is written here is the behaviour that reads them.
//!
//! Model-facing kinds, fields, enums, units, links and verbs, each mapped to
//! the vault table, column and typed command it stands for (the kind tables of
//! [#1135](https://github.com/srikanth235/centraid/issues/1135): an entity row
//! and its kind row, a flag or a container as the edge or the column that holds it). The tool schemas,
//! the kind card, the `where` parser's fields, the runtime's reads and writes
//! and the generator's vocabulary (through `nativetools export`) are all
//! generated from these rows. `tests/meta.rs` proves every mapped column exists in a
//! freshly founded vault, every mapped command is registered, and every enum
//! is exactly its column's CHECK list (the part the model leaves out is
//! declared in `UNEXPOSED`).
//!
//! Derived rather than restated where the vault states it: the Locker item
//! types are `centraid_vault::commands::locker::ITEM_TYPES` (built in a
//! `const` block, not copied), and the fields
//! `reveal` can open are the Locker columns the ontology registry marks
//! sealed.

use serde::Serialize;

/// Rows shown per result; the rest are counted and reachable through `@n`.
pub const ROW_CAP: usize = 12;
/// Rows a lookup (`find`) shows when more than `ROW_CAP` match: a
/// long candidate list is counted and narrowed, not read. `answer` keeps
/// `ROW_CAP`. Set it to `ROW_CAP` or more to switch the rule off.
pub const LOOKUP_CAP: usize = 6;

/// Rows a lookup over `total` matches shows.
#[must_use]
pub const fn lookup_shown(total: usize) -> usize {
    if total > ROW_CAP { LOOKUP_CAP } else { total }
}
/// Model calls per turn, errors included (SPEC §6.3).
pub const STEP_CAP: usize = 6;
/// Containers listed per kind in the vault directory (SPEC §6.0.4, §14).
pub const DIRECTORY_CAP: usize = 8;
/// Rows in a pre-grounding block (SPEC §6.1). No kind takes more than half of
/// them while another kind has a hit (`search::preground`).
pub const PREGROUND_CAP: usize = 8;
/// Linked rows a `find` of one row names per linked kind.
pub const OPEN_LINK_CAP: usize = 8;

impl Kind {
    #[must_use]
    pub fn spec(self) -> &'static KindSpec {
        KINDS
            .iter()
            .find(|spec| spec.kind == self)
            .expect("every kind has a row")
    }

    #[must_use]
    pub fn name(self) -> &'static str {
        self.spec().name
    }

    #[must_use]
    pub fn plural(self) -> &'static str {
        self.spec().plural
    }

    /// The model-facing spelling, case-insensitive; the plural is accepted.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let wanted = text.trim().to_lowercase().replace('_', " ");
        KINDS
            .iter()
            .find(|spec| spec.name == wanted || spec.plural == wanted)
            .map(|spec| spec.kind)
    }

    /// The count phrase: `1 task`, `3 tasks`.
    #[must_use]
    pub fn count(self, count: usize) -> String {
        if count == 1 {
            format!("1 {}", self.name())
        } else {
            format!("{count} {}", self.plural())
        }
    }

    /// The link a row of this kind holds its contents by: a list its tasks, a
    /// notebook its notes, an album its photos, a folder its documents, a task
    /// its subtasks. `None` for a kind that holds nothing.
    #[must_use]
    pub fn holds(self) -> Option<&'static Link> {
        let spec = self.spec();
        if spec.container {
            spec.links.first()
        } else {
            spec.links.iter().find(|link| link.via == Via::Subtask)
        }
    }
}

/// What a field holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldType {
    Text,
    Number,
    /// Currency units in the row's currency; stored as minor units.
    Money,
    Enum,
    Bool,
    /// A date that is not the kind's `date`: only `is set` / `is empty` in
    /// `where` (SPEC §4.1: `when` is the only date filter).
    Date,
}

/// Where a value lives in the vault.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Source {
    pub table: &'static str,
    pub column: &'static str,
}

const fn at(table: &'static str, column: &'static str) -> Source {
    Source { table, column }
}

/// One model-facing field.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Field {
    pub name: &'static str,
    #[serde(rename = "type")]
    pub ty: FieldType,
    pub unit: Option<&'static str>,
    /// `(model value, vault value)` for an enum.
    pub values: &'static [(&'static str, &'static str)],
    pub source: Source,
}

const fn field(name: &'static str, ty: FieldType, source: Source) -> Field {
    Field {
        name,
        ty,
        unit: None,
        values: &[],
        source,
    }
}

impl Field {
    const fn unit(mut self, unit: &'static str) -> Self {
        self.unit = Some(unit);
        self
    }
    const fn values(mut self, values: &'static [(&'static str, &'static str)]) -> Self {
        self.values = values;
        self
    }

    /// The vault spelling of a model enum value.
    #[must_use]
    pub fn vault_value(&self, model: &str) -> Option<&'static str> {
        self.values
            .iter()
            .find(|(name, _)| *name == model)
            .map(|(_, vault)| *vault)
    }

    /// The model spelling of a vault enum value.
    #[must_use]
    pub fn model_value(&self, vault: &str) -> Option<&'static str> {
        self.values
            .iter()
            .find(|(_, value)| *value == vault)
            .map(|(name, _)| *name)
    }

    /// `status (open|completed)`, `effort (min)`, `amount (USD)`.
    #[must_use]
    pub fn card(&self, currency: &str) -> String {
        match self.ty {
            FieldType::Enum => {
                let names: Vec<&str> = self.values.iter().map(|(name, _)| *name).collect();
                format!("{} ({})", self.name, names.join("|"))
            }
            FieldType::Money => format!("{} ({currency})", self.name),
            FieldType::Bool => format!("{} (yes|no)", self.name),
            FieldType::Date => format!("{} (date)", self.name),
            _ => match self.unit {
                Some(unit) => format!("{} ({unit})", self.name),
                None => self.name.to_owned(),
            },
        }
    }
}

/// The kind's one `date`, the only thing `when` filters on.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct DateSpec {
    pub label: &'static str,
    pub source: Source,
}

/// One edge a kind has to another kind, and how the vault holds it.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Link {
    pub kind: Kind,
    pub label: &'static str,
    pub via: Via,
}

/// The vault mechanism behind a link.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Via {
    /// An `attendee` edge, event to person.
    Attendee,
    /// An `about` edge: a note, a task or an event about what it names.
    About,
    /// `task.parent_id` — parent to subtask.
    Subtask,
    /// `task.project_id`.
    ListColumn,
    /// A `contains` edge (photo in album) or `note.notebook_id` (note in notebook).
    Entry,
    /// `document.folder_id`.
    FolderColumn,
    /// A `with` edge: a transaction (or a touch) with a person.
    With,
    /// A `depicts` edge: a photograph of a person, tagged by hand.
    Depicts,
}

/// One verb's row.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct VerbSpec {
    pub verb: Verb,
    pub name: &'static str,
    /// The args, as the model writes them.
    pub args: &'static str,
    /// Past tense for the write echo.
    pub done: &'static str,
    /// The flag word the verb sets or clears (`starred`, `archived`), for the verbs that are a flag.
    pub flag: Option<&'static str>,
    /// `(kind, typed command)` of the unqualified action; a verb applies to exactly these kinds.
    pub commands: &'static [(Kind, &'static str)],
}

/// THE ONE LOOKUP's row: the manifest action chat runs for `(verb, kind, qualifier)`, generated
/// from the manifests (`crates/assist/build.rs`). `action` is empty for an `unbacked` row of
/// `contracts/assist/verbs.json`, which no app declares yet and which runs as its bare command.
#[derive(Debug, Clone, Copy)]
pub struct ActionSpec {
    pub app: &'static str,
    pub action: &'static str,
    pub command: &'static str,
    pub verb: Verb,
    /// The field an `edit` targets (`edit:cadence`).
    pub qualifier: Option<&'static str>,
    pub kind: Kind,
    /// The input property that names the row.
    pub id_param: &'static str,
    /// Every property of the action's input, in the manifest's order.
    pub properties: &'static [&'static str],
    pub required: &'static [&'static str],
    /// `(property, the names chat says it under)`; the first name is the canonical one.
    pub aliases: &'static [(&'static str, &'static [&'static str])],
    /// `(property, JSON)` for a property that can only take one value.
    pub consts: &'static [(&'static str, &'static str)],
    /// `(property, JSON)` for a property the input leaves out and the action fills.
    pub defaults: &'static [(&'static str, &'static str)],
    /// The id properties the core mints when the input leaves them out.
    pub minted: &'static [&'static str],
    /// The action that takes it back, as the manifest names it.
    pub inverse: Option<InverseSpec>,
}

/// The action that undoes another, with the property that names the row for it.
#[derive(Debug, Clone, Copy)]
pub struct InverseSpec {
    pub app: &'static str,
    pub action: &'static str,
    pub command: &'static str,
    pub id_param: &'static str,
}

impl InverseSpec {
    /// What a door runs.
    #[must_use]
    pub const fn call(&self) -> crate::native::door::Call {
        crate::native::door::Call::bare(self.command)
    }
}

impl ActionSpec {
    /// Whether a manifest action backs the row (an `unbacked` row has none).
    #[must_use]
    pub const fn backed(&self) -> bool {
        !self.action.is_empty()
    }

    /// The property chat's `name` means: an alias of it, or its own name.
    #[must_use]
    pub fn property_named(&self, name: &str) -> Option<&'static str> {
        self.aliases
            .iter()
            .find(|(_, names)| names.contains(&name))
            .map(|(property, _)| *property)
            .or_else(|| {
                self.properties
                    .iter()
                    .copied()
                    .find(|property| *property == name)
            })
    }

    /// The names chat says this action's properties under, canonical ones, in the manifest's
    /// order: what a `create` or an `edit` takes.
    #[must_use]
    pub fn chat_names(&self) -> Vec<&'static str> {
        self.properties
            .iter()
            .filter_map(|property| {
                self.aliases
                    .iter()
                    .find(|(aliased, _)| aliased == property)
                    .and_then(|(_, names)| names.first().copied())
            })
            .collect()
    }

    /// The canonical chat name of a spelling (`due` is `date`), when it is a spelling and not
    /// already the canonical name.
    #[must_use]
    pub fn canonical_name(&self, spelling: &str) -> Option<&'static str> {
        self.aliases
            .iter()
            .find(|(_, names)| names.contains(&spelling))
            .and_then(|(_, names)| names.first().copied())
            .filter(|canonical| *canonical != spelling)
    }

    /// Whether the action's input has this property.
    #[must_use]
    pub fn takes(&self, property: &str) -> bool {
        self.properties.contains(&property)
    }

    /// What a door runs.
    #[must_use]
    pub const fn call(&self) -> crate::native::door::Call {
        crate::native::door::Call::bare(self.command)
    }
}

/// The action chat runs for `verb` on `kind`, and the `qualifier` of the field an edit targets;
/// `None` when no direct action serves the triple.
#[must_use]
pub fn lookup(verb: Verb, kind: Kind, qualifier: Option<&str>) -> Option<&'static ActionSpec> {
    ACTIONS
        .iter()
        .find(|row| row.verb == verb && row.kind == kind && row.qualifier == qualifier)
}

/// The actions that edit a kind, the qualified ones (one field each) after the one that edits
/// the kind's fields in general.
#[must_use]
pub fn edit_actions(kind: Kind) -> Vec<&'static ActionSpec> {
    let mut found: Vec<&'static ActionSpec> = ACTIONS
        .iter()
        .filter(|row| row.verb == Verb::Edit && row.kind == kind)
        .collect();
    found.sort_by_key(|row| row.qualifier.is_some());
    found
}

/// The action that edits `field` of `kind`: the one that names it (`edit:cadence`), else the one
/// whose input takes it (its name, or an alias of one of its properties).
#[must_use]
pub fn edit_action(kind: Kind, field: &str) -> Option<&'static ActionSpec> {
    lookup(Verb::Edit, kind, Some(field)).or_else(|| {
        edit_actions(kind)
            .into_iter()
            .find(|row| row.qualifier.is_none() && row.property_named(field).is_some())
    })
}

/// The args a `create` of `kind` takes, by the names chat says them under: what its create
/// action's input says them as, canonical names, in the manifest's order.
#[must_use]
pub fn create_args(kind: Kind) -> Vec<&'static str> {
    lookup(Verb::Create, kind, None)
        .map(ActionSpec::chat_names)
        .unwrap_or_default()
}

/// The canonical name of a `create` arg spelled another way (`due` for a task's `date`).
#[must_use]
pub fn create_arg_canonical(kind: Kind, spelling: &str) -> Option<&'static str> {
    lookup(Verb::Create, kind, None).and_then(|row| row.canonical_name(spelling))
}

/// Every field name a `create` or an `edit` carries as a parameter of its own (#1166): `name` and the fields of every
/// kind, under the names the model writes them (`create_args`, `edit_actions`), sorted and without repeats.
#[must_use]
pub fn flat_field_names() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = vec!["name"];
    for spec in KINDS {
        names.extend(spec.fields.iter().map(|field| field.name));
        names.extend(create_args(spec.kind));
        for action in edit_actions(spec.kind) {
            names.extend(action.chat_names());
        }
    }
    names.sort_unstable();
    names.dedup();
    names
}

/// One kind's row.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct KindSpec {
    /// The app whose card the kind's rows are.
    pub app: &'static str,
    /// The full-text domain whose hits are this kind's rows.
    pub search: Option<&'static str>,
    pub kind: Kind,
    pub name: &'static str,
    pub plural: &'static str,
    /// The vault kind the row is an entity of (`person`, `txn`, `project`), the word search and a
    /// card name it by.
    pub entity: &'static str,
    /// The table of the kind's own row; its key is `pk`, and its `entity` row carries the name.
    pub table: &'static str,
    pub pk: &'static str,
    /// Where the row's name lives.
    pub name_source: Source,
    pub date: Option<DateSpec>,
    pub fields: &'static [Field],
    pub links: &'static [Link],
    /// `true` when rows can be trashed and restored.
    pub trash: bool,
    /// A container the vault directory lists (SPEC §6.0.4).
    pub container: bool,
}

impl KindSpec {
    #[must_use]
    pub fn field(&self, name: &str) -> Option<&'static Field> {
        self.fields.iter().find(|field| field.name == name)
    }

    #[must_use]
    pub fn link_to(&self, other: Kind) -> Option<&'static Link> {
        self.links.iter().find(|link| link.kind == other)
    }

    #[must_use]
    pub fn verbs(&self) -> Vec<Verb> {
        VERBS
            .iter()
            .filter(|spec| spec.commands.iter().any(|(kind, _)| *kind == self.kind))
            .map(|spec| spec.verb)
            .collect()
    }

    /// Field names valid in `where` for this kind.
    #[must_use]
    pub fn where_fields(&self) -> Vec<&'static str> {
        self.fields.iter().map(|field| field.name).collect()
    }
}

/// A value of a CHECK-constrained enum column that the model deliberately
/// cannot say. `tests/meta.rs` proves, for every enum field, that the vault
/// values the model can say plus these are exactly the CHECK's list: no
/// silent subset. The reason must say why the model does not get the value.
#[derive(Debug, Clone, Copy)]
pub struct Unexposed {
    pub table: &'static str,
    pub column: &'static str,
    pub value: &'static str,
    pub reason: &'static str,
}

/// The CHECK values the model's enums leave out: only a transaction's `pending`.
pub const UNEXPOSED: &[Unexposed] = &[Unexposed {
    table: "txn",
    column: "status",
    value: "pending",
    reason: "Money's import writes only posted rows and the member voids one; a pending row is a provider state no member action makes",
}];

/// `log kind:` values, stored as the activity kind notation.
pub const LOG_KINDS: &[&str] = &["call", "message", "visit", "coffee"];

/// A kind the catalog declares and the runtime does not read or write yet (`live: declared` in its
/// app's manifest): the row exists so the catalog is whole and its columns are checked against the
/// vault, and a lane that wires the kind flips the manifest and gets a `Kind` variant.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct DeclaredKind {
    pub app: &'static str,
    pub id: &'static str,
    pub name: &'static str,
    pub plural: &'static str,
    pub entity: &'static str,
    pub table: &'static str,
    pub pk: &'static str,
    pub name_source: Source,
    pub date: Option<DateSpec>,
    pub fields: &'static [Field],
    pub trash: bool,
    pub container: bool,
}

/// A direct chat action the runtime cannot run yet: its verb is not live, or its kind is not
/// writable. The catalog says what chat should do; this says what is still to wire.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct DeclaredVerb {
    pub app: &'static str,
    pub action: &'static str,
    pub verb: &'static str,
    pub kind: &'static str,
    pub command: &'static str,
    pub reason: &'static str,
}

// THE TABLES ARE THE MANIFESTS' (`crates/assist/build.rs`): `Kind`, `Kind::ALL`, `KINDS`, `Verb`,
// `VERBS`, `ACTIONS`, `DECLARED_KINDS` and `DECLARED_VERBS` are generated from each app's `kinds` and its
// actions' `verb`/`kind`/`inverse`/`command`/`aliases`, and from `contracts/assist/verbs.json`. Nothing about a
// kind or a verb row is written here; what stays here is the behaviour that reads them.
include!(concat!(env!("OUT_DIR"), "/catalog.rs"));

impl Verb {
    #[must_use]
    pub fn spec(self) -> &'static VerbSpec {
        VERBS
            .iter()
            .find(|spec| spec.verb == self)
            .expect("every verb has a row")
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let wanted = text.trim().to_lowercase();
        VERBS
            .iter()
            .find(|spec| spec.name == wanted)
            .map(|spec| spec.verb)
    }

    /// The action this verb runs on this kind, if it applies: the one that does not name a field.
    #[must_use]
    pub fn action(self, kind: Kind) -> Option<&'static ActionSpec> {
        lookup(self, kind, None)
    }

    /// The typed command this verb runs on this kind, if it applies.
    #[must_use]
    pub fn command(self, kind: Kind) -> Option<&'static str> {
        self.action(kind).map(|row| row.command)
    }

    #[must_use]
    pub fn kinds(self) -> Vec<Kind> {
        self.spec().commands.iter().map(|(kind, _)| *kind).collect()
    }
}

/// The verb that puts a task in a status, by the VAULT's word for it: closing, reopening and
/// cancelling are three actions, not one action with a status argument.
#[must_use]
pub fn task_status_verb(vault_status: &str) -> Option<Verb> {
    match vault_status {
        "done" => Some(Verb::Complete),
        "open" => Some(Verb::Reopen),
        "cancelled" => Some(Verb::Cancel),
        _ => None,
    }
}

/// `reveal` field names → the sealed Locker column each opens. The sealed set
/// is the ontology registry's; a name here whose column is not sealed there
/// fails `tests/meta.rs`.
/// WHERE A LOCKER ITEM KEEPS `username`, `url` AND `notes`, by type. The
/// vault gives each type its own columns and nulls the rest on every write
/// (`centraid_vault::commands::locker`, `type_fields`): a login keeps all
/// three, a note keeps its text in the SEALED `content`, the nine template
/// types keep only `notes`, and a card, identity, wifi or password item keeps
/// none of them. `None` means the type cannot hold the field. The table is
/// checked against the vault itself in `tests/meta.rs`.
#[must_use]
pub fn locker_column(item_type: &str, field: &str) -> Option<&'static str> {
    match (item_type, field) {
        ("login", "username") => Some("username"),
        ("login", "url") => Some("url"),
        ("note", "notes") => Some("content"),
        ("card" | "identity" | "wifi" | "password" | "note", _) | (_, "username" | "url") => None,
        (_, "notes") => Some("notes"),
        _ => None,
    }
}

/// The locker types that keep a model field, for an error that names them.
#[must_use]
pub fn locker_types_holding(field: &str) -> Vec<&'static str> {
    centraid_vault::commands::locker::ITEM_TYPES
        .iter()
        .copied()
        .filter(|item_type| locker_column(item_type, field).is_some())
        .collect()
}

/// The sealed column a locker type keeps for a secret field, when it keeps it:
/// `password` on a login, wifi or password item, `code` (the one-time seed) on a
/// login, `card_number` and `cvv` on a card. `create` seals the value under the
/// locker key; any other type would null it without a word, so a create that
/// carries one is normalised first (`normalize.rs`).
#[must_use]
pub fn locker_secret_column(item_type: &str, field: &str) -> Option<&'static str> {
    let column = REVEAL_FIELDS
        .iter()
        .find(|(name, column)| *name == field && *column != "content")
        .map(|(_, column)| *column)?;
    let keeps = centraid_vault::commands::locker::secret_keys_of(item_type);
    keeps.contains(&column).then_some(column)
}

pub const REVEAL_FIELDS: &[(&str, &str)] = &[
    ("password", "password"),
    ("code", "otp_seed"),
    ("card_number", "card_number"),
    ("cvv", "cvv"),
    ("content", "content"),
];

/// Other names for the secrets a locker item keeps (nt14 N4), a closed table: the word as folded
/// (lowercase, hyphen and underscore a space) and the field of `REVEAL_FIELDS` it asks for.
/// `pin` and every word not here stay the error that names the fields.
const REVEAL_SYNONYMS: &[(&str, &str)] = &[
    ("2fa", "code"),
    ("otp", "code"),
    ("totp", "code"),
    ("authenticator", "code"),
    ("auth code", "code"),
    ("cvc", "cvv"),
    ("cvv2", "cvv"),
    ("security code", "cvv"),
    ("card", "card_number"),
    ("card no", "card_number"),
    ("card num", "card_number"),
    ("pass", "password"),
    ("pw", "password"),
];

/// Whether a word is a kind of the vault or another word for one (`doc`, `pic`,
/// `login`, `contact`, `bill`): a noun that says what a row is, not a word of its name. A closed
/// table over `Kind::parse` (nt15 R4: it is no content word of a name).
#[must_use]
pub fn kind_word(word: &str) -> bool {
    const OTHER: &[&str] = &[
        "bill",
        "bills",
        "doc",
        "docs",
        "pic",
        "pics",
        "picture",
        "pictures",
        "image",
        "images",
        "contact",
        "contacts",
        "persons",
        "login",
        "logins",
        "memo",
        "memos",
        "todo",
        "todos",
        "appointment",
        "appointments",
        "item",
        "items",
    ];
    let folded = word.trim().to_lowercase();
    Kind::parse(&folded).is_some() || OTHER.contains(&folded.as_str())
}

/// Every way a person names the secret `field` of `REVEAL_FIELDS` (nt15 R1s): its own name (with
/// a space for an underscore, `card number`), the synonyms of `REVEAL_SYNONYMS` and, for the
/// sealed content of a note item, `notes`. A word of the message that is one of these asks for it.
#[must_use]
pub fn reveal_names(field: &str) -> Vec<String> {
    let mut names = vec![field.replace('_', " ")];
    names.extend(
        REVEAL_SYNONYMS
            .iter()
            .filter(|(_, meant)| *meant == field)
            .map(|(name, _)| (*name).to_owned()),
    );
    if field == "content" {
        names.push("notes".to_owned());
    }
    names
}

/// The field of `REVEAL_FIELDS` a word asks for by another name (nt14 N4).
#[must_use]
pub fn reveal_synonym(word: &str) -> Option<&'static str> {
    let folded: Vec<String> = word
        .trim()
        .trim_matches('"')
        .to_lowercase()
        .split(|c: char| c.is_whitespace() || c == '-' || c == '_' || c == '.')
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect();
    let folded = folded.join(" ");
    REVEAL_SYNONYMS
        .iter()
        .find(|(name, _)| *name == folded)
        .map(|(_, field)| *field)
}

/// Task priority as the vault stores it: Todoist's scale, 0 unset and 1..9 with
/// HIGHER MORE URGENT — NOT RFC 5545's 1-is-highest. The Tasks board sorts
/// "priority desc" (D-1020-S5), `agenda.proto` says the same, and the phone's
/// !, !! and !!! chips are 1 / 2 / 3, so a model told "1 highest" would file
/// its most urgent task as the app's least (Q-1047-10).
pub const PRIORITY_SCALE: &str = "9 highest..1 lowest, 0 none";

/// Value operations (SPEC §4.3).
pub const OPS: &[&str] = &["count", "sum", "avg", "min", "max", "compare"];

/// Decline reasons (SPEC §4).
pub const DECLINE_REASONS: &[&str] = &[
    "out_of_scope",
    "unbounded_destruction",
    "fabricated_secret",
    "never_mind",
    "not_found",
];

/// The eight tools, in the order the prompt lists them (#1166).
pub const TOOLS: &[&str] = &[
    "find", "compute", "create", "edit", "do", "answer", "ask", "decline",
];

/// The tools that change the vault. `create` and `edit` are the verbs of the same name; `do`
/// names its verb.
pub const WRITE_TOOLS: &[&str] = &["create", "edit", "do"];

/// Whether `tool` changes the vault.
#[must_use]
pub fn is_write(tool: &str) -> bool {
    WRITE_TOOLS.contains(&tool)
}

/// The verb a write call runs: the tool's own for `create` and `edit`, the `verb` argument of
/// `do`. `None` for a call that is no write, or a `do` with no verb.
#[must_use]
pub fn write_verb<'a>(
    tool: &'a str,
    args: &'a serde_json::Map<String, serde_json::Value>,
) -> Option<&'a str> {
    match tool {
        "create" | "edit" => Some(tool),
        "do" => args.get("verb").and_then(serde_json::Value::as_str),
        _ => None,
    }
}

/// The tool a verb is called through: `create` and `edit` are tools, every other verb is a `do`.
#[must_use]
pub fn tool_of_verb(verb: &str) -> &'static str {
    match verb {
        "create" => "create",
        "edit" => "edit",
        _ => "do",
    }
}

/// Parameters of the selector (SPEC §4.1).
pub const SELECTOR_PARAMS: &[&str] = &[
    "kind",
    "name",
    "where",
    "when",
    "linked_to",
    "within",
    "exclude",
    "order",
    "limit",
    "trashed",
];

/// Selector parameters a multi-kind selector may use.
pub const MULTI_KIND_PARAMS: &[&str] = &[
    "kind",
    "name",
    "when",
    "linked_to",
    "within",
    "exclude",
    "limit",
    "trashed",
];

/// Every (table, column) the table maps, for the schema test and the export.
#[must_use]
pub fn mapped_columns() -> Vec<(&'static str, &'static str)> {
    let mut out = Vec::new();
    for spec in KINDS {
        out.push((spec.table, spec.pk));
        out.push((spec.name_source.table, spec.name_source.column));
        if let Some(date) = spec.date {
            out.push((date.source.table, date.source.column));
        }
        for field in spec.fields {
            out.push((field.source.table, field.source.column));
        }
    }
    // The declared kinds are checked against the vault too: a catalog row with a column the vault
    // lacks is wrong before any lane wires it.
    for spec in DECLARED_KINDS {
        out.push((spec.table, spec.pk));
        out.push((spec.name_source.table, spec.name_source.column));
        if let Some(date) = spec.date {
            out.push((date.source.table, date.source.column));
        }
        for field in spec.fields {
            out.push((field.source.table, field.source.column));
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// Every typed command the table names, declared rows included.
#[must_use]
pub fn mapped_commands() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = VERBS
        .iter()
        .flat_map(|spec| spec.commands.iter().map(|(_, command)| *command))
        .collect();
    out.extend(ACTIONS.iter().map(|row| row.command));
    out.extend(DECLARED_VERBS.iter().map(|row| row.command));
    out.extend([
        "edge.add",
        "edge.remove",
        "flag.set",
        "flag.clear",
        "task.cancel",
        "task.reopen",
    ]);
    out.sort_unstable();
    out.dedup();
    out
}

#[cfg(test)]
mod locker_schema_tests {
    use centraid_vault::commands::locker::{ITEM_TYPES, secret_keys, secret_keys_of};

    #[test]
    fn every_reveal_field_is_a_cell_the_schema_seals() {
        let sealed = secret_keys();
        for (field, column) in super::REVEAL_FIELDS {
            assert!(
                sealed.contains(column),
                "{field} reveals {column}, which the schema does not seal"
            );
        }
    }

    #[test]
    fn a_secret_column_is_the_types_own_cell() {
        for item_type in ITEM_TYPES {
            for (field, column) in super::REVEAL_FIELDS {
                let found = super::locker_secret_column(item_type, field);
                let owned = *column != "content" && secret_keys_of(item_type).contains(column);
                assert_eq!(found, owned.then_some(*column), "{item_type} {field}");
            }
        }
    }
}

#[cfg(test)]
mod direct_route_tests {
    use super::{
        ACTIONS, ActionSpec, Kind, VERBS, Verb, edit_action, edit_actions, flat_field_names, lookup,
    };

    fn has_action(command: &str) -> bool {
        ACTIONS.iter().any(|action| action.command == command)
    }

    fn has_kind_action(command: &str, kind: Kind) -> bool {
        ACTIONS
            .iter()
            .any(|action| action.command == command && action.kind == kind)
    }

    #[test]
    fn unsupported_assistant_routes_are_not_advertised_or_resolvable() {
        for command in [
            "checkpoint.record",
            "event.add_guest",
            "event.split",
            "alert.snooze",
            "reminder.add",
            "reminder.remove",
            "txn.split",
            "note.restore_version",
            "document.restore_version",
            "photo.set_place",
            "locker.set_field",
            "locker.remove_field",
            "container.move",
            "container.style",
            "album.set_cover",
            "tag.color",
            "entity.move",
        ] {
            assert!(
                !has_action(command),
                "{command} must not appear in Assist ACTIONS"
            );
        }
        for spec in VERBS {
            assert!(
                spec.commands.iter().all(|(_, command)| !matches!(
                    *command,
                    "checkpoint.record"
                        | "event.add_guest"
                        | "event.split"
                        | "alert.snooze"
                        | "reminder.add"
                        | "reminder.remove"
                        | "txn.split"
                        | "note.restore_version"
                        | "document.restore_version"
                        | "photo.set_place"
                        | "locker.set_field"
                        | "locker.remove_field"
                        | "container.move"
                        | "container.style"
                        | "album.set_cover"
                        | "tag.color"
                        | "entity.move"
                )),
                "unsupported direct route leaked into {} command map",
                spec.name
            );
        }
        assert!(lookup(Verb::Edit, Kind::Photo, Some("place")).is_none());
        assert!(lookup(Verb::Edit, Kind::Transaction, Some("split")).is_none());
        assert!(edit_action(Kind::Transaction, "split").is_none());
        for (command, kind) in [
            ("container.move", Kind::Folder),
            ("container.move", Kind::Notebook),
            ("container.move", Kind::Album),
            ("container.move", Kind::List),
            ("container.style", Kind::Folder),
            ("container.style", Kind::Notebook),
            ("container.style", Kind::Album),
            ("container.style", Kind::List),
            ("album.set_cover", Kind::Album),
            ("tag.color", Kind::Document),
            ("entity.move", Kind::Event),
            ("entity.move", Kind::Document),
            ("entity.move", Kind::Workout),
            ("entity.move", Kind::LockerItem),
            ("entity.move", Kind::Transaction),
            ("entity.move", Kind::Note),
            ("entity.move", Kind::Task),
            ("entity.move", Kind::Person),
            ("entity.move", Kind::Folder),
            ("entity.move", Kind::Notebook),
        ] {
            assert!(!has_kind_action(command, kind), "{command} on {kind:?}");
        }
        assert!(!has_kind_action("entity.trash", Kind::Account));
        assert!(!has_kind_action("entity.restore", Kind::Account));
        assert!(has_kind_action("entity.trash", Kind::Note));
        assert!(has_kind_action("entity.restore", Kind::Event));
        assert!(has_kind_action("locker.edit_item", Kind::LockerItem));
        assert!(!has_action("locker.set_field"));
        assert!(!has_action("locker.remove_field"));
        assert!(lookup(Verb::Edit, Kind::LockerItem, None).is_some());
        assert!(lookup(Verb::Edit, Kind::LockerItem, Some("field")).is_none());
        assert!(lookup(Verb::Delete, Kind::LockerItem, Some("field")).is_none());
        assert!(lookup(Verb::Delete, Kind::Account, None).is_none());
        assert!(lookup(Verb::Restore, Kind::Account, None).is_none());
        assert!(lookup(Verb::Delete, Kind::Note, None).is_some());
        assert!(lookup(Verb::Restore, Kind::Event, None).is_some());
        for spec in VERBS {
            assert!(!spec.commands.contains(&(Kind::Account, "entity.trash")));
            assert!(!spec.commands.contains(&(Kind::Account, "entity.restore")));
        }
        assert!(lookup(Verb::Edit, Kind::Event, Some("guest")).is_none());
        assert_eq!(
            lookup(Verb::Reschedule, Kind::Event, None).map(|action| action.command),
            Some("event.edit_occurrence"),
            "Event reschedule is planned as a faithful event.edit for nonrecurring events"
        );
        assert!(lookup(Verb::Reschedule, Kind::Event, Some("split")).is_none());
        assert!(lookup(Verb::Restore, Kind::Note, Some("version")).is_none());
        assert!(lookup(Verb::Restore, Kind::Document, Some("version")).is_none());
        assert!(lookup(Verb::Log, Kind::Account, None).is_none());
        assert!(edit_action(Kind::Photo, "place").is_none());
        let event_edit_names: Vec<_> = edit_actions(Kind::Event)
            .iter()
            .flat_map(|action| action.chat_names())
            .collect();
        assert!(!event_edit_names.contains(&"guest"));
        assert!(!event_edit_names.contains(&"reminder"));
        let flat_names = flat_field_names();
        for unsupported in [
            "guest",
            "field",
            "snooze",
            "reminder",
            "no_reminder",
            "split",
            "version",
            "place",
            "color",
            "cover",
            "label_color",
            "move",
        ] {
            assert!(
                !flat_names.contains(&unsupported),
                "unsupported route arg {unsupported} leaked into grammar names"
            );
        }
        assert!(edit_actions(Kind::Task).iter().all(|action| {
            !matches!(
                action.command,
                "alert.snooze" | "reminder.add" | "reminder.remove"
            )
        }));
    }

    #[test]
    fn faithful_direct_routes_remain_available() {
        assert!(ACTIONS.iter().any(|action: &ActionSpec| {
            action.command == "photo.edit" && action.kind == Kind::Photo
        }));
        assert!(lookup(Verb::Respond, Kind::Event, None).is_some());
        assert!(lookup(Verb::AddTo, Kind::Task, None).is_some());
        let account_create = lookup(Verb::Create, Kind::Account, None)
            .expect("ordinary account creation remains available");
        assert_eq!(
            account_create.inverse.map(|inverse| inverse.command),
            Some("entity.trash"),
            "account creation retains its ordinary Undo inverse"
        );
    }
}
