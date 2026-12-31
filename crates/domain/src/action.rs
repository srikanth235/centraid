//! THE ACTION CATALOGUE (app-plane §4, M4).
//!
//! An action is `(kind, verb, qualifier)` and wraps **one vault command**, or the same command
//! over `ids[]`. Its name is the command's: `<kind>.<verb>`, with `/<qualifier>` when the
//! qualifier is what tells two actions of one command apart. Actions belong to kinds, not apps.
//!
//! [`ACTION_VERBS`] and [`SYSTEM_VERBS`] together are the vault's verbs
//! (`crates/vault/tests/command_list.rs`): a new vault verb must be classified.

/// The verbs a member or the assistant intends. System verbs belong to services such as
/// chat history and are never exposed to the assistant as actions.
pub const ACTION_VERBS: [&str; 102] = [
    "add",
    "add_date",
    "add_guest",
    "add_item",
    "add_note",
    "add_org",
    "add_relationship",
    "add_repeat",
    "append",
    "apply",
    "apply_repeat",
    "asset_add",
    "asset_remove",
    "asset_reorder",
    "cancel",
    "categorize",
    "clear",
    "complete",
    "confirm_match",
    "delete",
    "dismiss_match",
    "duplicate_item",
    "edit",
    "edit_date",
    "edit_item",
    "edit_occurrence",
    "edit_org",
    "edit_repeat",
    "edit_pdf",
    "empty_trash",
    "export",
    "export_all",
    "export_csv",
    "export_ics",
    "export_json",
    "export_vcf",
    "export_zip",
    "import",
    "import_apple_xml",
    "import_csv",
    "import_ics",
    "import_loan_payment",
    "import_repeat",
    "import_vcf",
    "keep_here",
    "keep_version",
    "link_transfer",
    "locate",
    "mark_gone",
    "merge",
    "move",
    "organize",
    "pay_loan",
    "prefer_contact_point",
    "purge",
    "record",
    "remove",
    "remove_contact_point",
    "remove_date",
    "remove_item",
    "remove_org",
    "remove_field",
    "add_mention",
    "remove_mention",
    "remove_passkey",
    "rename",
    "reopen",
    "reconsider_match",
    "reorder_contact_points",
    "replace",
    "respond",
    "respond_repeat",
    "restore",
    "restore_repeat",
    "restore_version",
    "retitle",
    "save",
    "save_contact_point",
    "section_add",
    "section_edit",
    "section_remove",
    "set",
    "set_avatar",
    "set_birthday_alerts",
    "set_cover",
    "set_field",
    "set_loan",
    "set_new_alerts",
    "set_passkey",
    "set_relationship",
    "set_signature",
    "snooze",
    "split",
    "stop",
    "stop_repeat",
    "take_stated",
    "toggle_item",
    "totp_code",
    "transfer",
    "trash",
    "undo_loan_payment",
    "unlink_transfer",
];

/// Internal service operations, including transcript management.
pub const SYSTEM_VERBS: [&str; 24] = [
    "advance_cursor",
    "calendar",
    "camera_roll",
    "collect",
    "contacts",
    "counts",
    "drop",
    "files",
    "health",
    "health_readings",
    "mark_read",
    "mark_unlock_failed",
    "mark_unlocked",
    "mark_used",
    "reminders",
    "remember_layout",
    "restore_many",
    "revise_reply",
    "save_turn",
    "settle_proposal",
    "stage",
    "statement",
    "undo",
    "write",
];

/// Commands called by a core service or room host that have an action-like command name but are
/// not exposed as member actions. This includes the health follower's day totals and atomic
/// multi-record history restoration. Every followed store's pass (`follow.contacts`, …) has a
/// system verb of its own, so only `follow.stop` and `follow.take_stated` are actions.
pub const SYSTEM_COMMANDS: [&str; 2] = ["measurement.record", "history.restore_many"];

/// The most ids an action takes at once.
pub const MAX_TARGETS: usize = 500;

/// The type of one input field, as the vault command's input says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ty {
    Text,
    /// Text field whose command schema permits explicit `null`, whether required or optional.
    NullableText,
    Int,
    Num,
    Bool,
    List,
    Object,
    /// One of these words.
    OneOf(&'static [&'static str]),
    /// One of these words, or explicit `null` to inherit/clear the value.
    NullableOneOf(&'static [&'static str]),
}

/// One field of an action's input.
#[derive(Debug, Clone, Copy)]
pub struct Field {
    pub name: &'static str,
    pub ty: Ty,
    pub required: bool,
    /// An id the core mints when the input leaves it out.
    pub minted: bool,
    pub screen: bool,
    pub money: bool,
}

impl Field {
    #[must_use]
    pub const fn money(mut self) -> Self {
        self.money = true;
        self
    }
}

/// A required field.
#[must_use]
pub const fn req(name: &'static str, ty: Ty) -> Field {
    Field {
        name,
        ty,
        required: true,
        minted: false,
        screen: false,
        money: false,
    }
}

/// An optional field.
#[must_use]
pub const fn opt(name: &'static str, ty: Ty) -> Field {
    Field {
        name,
        ty,
        required: false,
        minted: false,
        screen: false,
        money: false,
    }
}

#[must_use]
pub const fn screen(name: &'static str, ty: Ty) -> Field {
    Field {
        screen: true,
        ..opt(name, ty)
    }
}

/// An id the core mints when it is left out.
#[must_use]
pub const fn mint(name: &'static str) -> Field {
    Field {
        name,
        ty: Ty::Text,
        required: false,
        minted: true,
        screen: false,
        money: false,
    }
}

/// An id the core mints and the command requires.
#[must_use]
pub const fn mint_req(name: &'static str) -> Field {
    Field {
        name,
        ty: Ty::Text,
        required: true,
        minted: true,
        screen: false,
        money: false,
    }
}

/// What an action acts on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// One row, or the one it makes.
    One,
    /// `ids[]`, 1 to [`MAX_TARGETS`], atomic: one commit, one `invoke_key`, one Undo.
    Set,
}

/// Where the member stands when they press `+`, and the input it fills.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Inside a notebook, folder, task list, calendar or task: `parent_id`.
    Home,
    /// Inside an album or list: the `contains` edge, in the same commit.
    Member,
    /// Inside an account: `account_id`.
    Account,
    /// A calendar day: the start day.
    Day,
    /// From a person's page: a `with` or `about` edge, in the same commit.
    Person,
}

/// How Undo takes an action back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Inverse {
    /// The paired action, by name, over the same ids (or the ids the commit made).
    Pair(&'static str),
    /// Each `(entity, seq)` the commit wrote, put back from its history.
    Restore,
    /// Not undoable.
    None,
}

/// Whether, and how, the member is asked first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confirm {
    /// Everything with an Undo: the status line says what happened.
    None,
    /// A `confirm` block in a sheet: what cannot be taken back, or takes much with it.
    Outlined,
    /// The OS owner check, then the action.
    Owner,
}

/// Why a card, and not the model, finishes an action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handoff {
    /// The member picks the file.
    PickFile,
    /// A Locker secret is revealed behind its wall.
    Reveal,
    /// A confirmation sheet for a high-impact action; it may still be undoable.
    Destructive,
    /// The OS owner check comes first: an export.
    OwnerCheck,
    /// The model has no word for what it acts on yet: a card opens the screen.
    Open,
}

/// What the model says for an action: its verb, the kinds it
/// says it on, and the narrowing it names (`edit:cadence`). `(verb, kind, qualifier)` names one
/// action, so two actions never say the same triple.
#[derive(Debug, Clone, Copy)]
pub struct Say {
    pub verb: &'static str,
    /// Chat kinds ([`crate::chat::KINDS`]), by id.
    pub kinds: &'static [&'static str],
    pub qualifier: Option<&'static str>,
    /// `(input field, JSON)` for a field this action can only take one value of.
    pub fixed: &'static [(&'static str, &'static str)],
    /// `(input field, JSON)` for a field the model leaves out and the action fills.
    pub filled: &'static [(&'static str, &'static str)],
}

/// How chat reaches an action. Every action has one: no action is screen-only.
#[derive(Debug, Clone, Copy)]
pub enum Chat {
    /// The model's call runs as `actor='assistant'`; the answer shows a card with Undo.
    Direct(Say),
    /// A card opens the screen with the inputs filled.
    Handoff(Handoff),
    /// A card, and the model has a word for it: it says the verb, and the card is what answers.
    Card(Handoff, Say),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Planner {
    InApp,
    Write,
}

/// One action.
#[derive(Debug, Clone, Copy)]
pub struct ActionDecl {
    pub planner: Planner,
    /// An entity kind, or a command group (`entity`, `flag`, `edge`, …).
    pub kind: &'static str,
    pub verb: &'static str,
    /// What tells this action from another of the same `(kind, verb)`: an arrival route, or the
    /// one field a narrow edit sets.
    pub qualifier: Option<&'static str>,
    /// The vault command it wraps.
    pub command: &'static str,
    /// The command's input, typed.
    pub input: &'static [Field],
    pub target: Target,
    pub here: &'static [Scope],
    /// Commands run in the same commit when a `Member` or `Person` scope is present; Undo
    /// inverts all.
    pub with: &'static [&'static str],
    pub inverse: Inverse,
    pub confirm: Confirm,
    pub chat: Chat,
    /// Staged fixed chat fields, retained so builder calls work in either order.
    pub chat_fixed: &'static [(&'static str, &'static str)],
    /// Staged filled chat fields, retained so builder calls work in either order.
    pub chat_filled: &'static [(&'static str, &'static str)],
}

impl ActionDecl {
    /// What the model says to ask for this action, when it has a word for it.
    #[must_use]
    pub const fn says(&self) -> Option<&Say> {
        match &self.chat {
            Chat::Direct(say) | Chat::Card(_, say) => Some(say),
            Chat::Handoff(_) => None,
        }
    }

    /// Why a card finishes it, when one does.
    #[must_use]
    pub const fn handoff(&self) -> Option<Handoff> {
        match self.chat {
            Chat::Handoff(reason) | Chat::Card(reason, _) => Some(reason),
            Chat::Direct(_) => None,
        }
    }

    /// The name Undo and the census use: `kind.verb`, or `kind.verb/qualifier`.
    #[must_use]
    pub fn name(&self) -> String {
        match self.qualifier {
            Some(qualifier) => format!("{}.{}/{qualifier}", self.kind, self.verb),
            None => format!("{}.{}", self.kind, self.verb),
        }
    }
}

/// An action over `command`, `kind` and `verb`, taking `input`. It acts on one row, fills
/// nothing from where the member stands, puts back from history, asks nothing, and must be given
/// its chat surface.
#[must_use]
pub const fn act(
    planner: Planner,
    kind: &'static str,
    verb: &'static str,
    command: &'static str,
    input: &'static [Field],
) -> ActionDecl {
    ActionDecl {
        planner,
        kind,
        verb,
        qualifier: None,
        command,
        input,
        target: Target::One,
        here: &[],
        with: &[],
        inverse: Inverse::Restore,
        confirm: Confirm::None,
        chat: Chat::Handoff(Handoff::PickFile),
        chat_fixed: &[],
        chat_filled: &[],
    }
}

impl ActionDecl {
    /// What tells it from another action of the same kind and verb.
    #[must_use]
    pub const fn q(mut self, qualifier: &'static str) -> Self {
        self.qualifier = Some(qualifier);
        self
    }

    /// It takes `ids[]`.
    #[must_use]
    pub const fn set(mut self) -> Self {
        self.target = Target::Set;
        self
    }

    #[must_use]
    pub const fn here(mut self, here: &'static [Scope]) -> Self {
        self.here = here;
        self
    }

    #[must_use]
    pub const fn with(mut self, with: &'static [&'static str]) -> Self {
        self.with = with;
        self
    }

    /// Undo runs this action, by name.
    #[must_use]
    pub const fn pair(mut self, action: &'static str) -> Self {
        self.inverse = Inverse::Pair(action);
        self
    }

    /// Undo cannot take it back.
    #[must_use]
    pub const fn irreversible(mut self) -> Self {
        self.inverse = Inverse::None;
        self
    }

    #[must_use]
    pub const fn outlined(mut self) -> Self {
        self.confirm = Confirm::Outlined;
        self
    }

    #[must_use]
    pub const fn owner(mut self) -> Self {
        self.confirm = Confirm::Owner;
        self
    }

    /// The model says `verb` on `kinds`.
    #[must_use]
    pub const fn say(mut self, verb: &'static str, kinds: &'static [&'static str]) -> Self {
        self.chat = Chat::Direct(Say {
            verb,
            kinds,
            qualifier: None,
            fixed: self.chat_fixed,
            filled: self.chat_filled,
        });
        self
    }

    /// The model says `verb:qualifier` on `kinds`.
    #[must_use]
    pub const fn say_q(
        mut self,
        verb: &'static str,
        kinds: &'static [&'static str],
        qualifier: &'static str,
    ) -> Self {
        self.chat = Chat::Direct(Say {
            verb,
            kinds,
            qualifier: Some(qualifier),
            fixed: self.chat_fixed,
            filled: self.chat_filled,
        });
        self
    }

    /// Input fields this action can only take one value of.
    #[must_use]
    pub const fn fixed(mut self, fixed: &'static [(&'static str, &'static str)]) -> Self {
        self.chat_fixed = fixed;
        if let Chat::Direct(say) = &mut self.chat {
            say.fixed = fixed;
        } else if let Chat::Card(_, say) = &mut self.chat {
            say.fixed = fixed;
        }
        self
    }

    /// Input fields the model leaves out and the action fills.
    #[must_use]
    pub const fn filled(mut self, filled: &'static [(&'static str, &'static str)]) -> Self {
        self.chat_filled = filled;
        if let Chat::Direct(say) = &mut self.chat {
            say.filled = filled;
        } else if let Chat::Card(_, say) = &mut self.chat {
            say.filled = filled;
        }
        self
    }

    /// A card finishes it, and the model says `verb` on `kinds` to ask for it.
    #[must_use]
    pub const fn card(
        mut self,
        reason: Handoff,
        verb: &'static str,
        kinds: &'static [&'static str],
    ) -> Self {
        self.chat = Chat::Card(
            reason,
            Say {
                verb,
                kinds,
                qualifier: None,
                fixed: self.chat_fixed,
                filled: self.chat_filled,
            },
        );
        self
    }

    /// A card finishes it.
    #[must_use]
    pub const fn hand(mut self, reason: Handoff) -> Self {
        self.chat = Chat::Handoff(reason);
        self
    }
}

/// Semantic meaning of an action input field, declared once in `crates/domain`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SemanticType {
    Text,
    Money,
    Date,
    DateTime,
    Number,
    Phone,
    Email,
    ContactValue,
    Bool,
    EntityRef,
    SetRef,
    TextList(usize),
    RefList(usize),
    Splits(usize),
    Enum(&'static [&'static str]),
}

/// Returns the semantic type for one field of `decl`.
#[must_use]
pub fn semantic_type(decl: &ActionDecl, field: &Field) -> SemanticType {
    if field.money {
        return SemanticType::Money;
    }
    let name = field.name;
    match field.ty {
        Ty::OneOf(vals) | Ty::NullableOneOf(vals) => SemanticType::Enum(vals),
        Ty::Bool => SemanticType::Bool,
        Ty::Int | Ty::Num => SemanticType::Number,
        Ty::List => match (decl.kind, name) {
            (_, "ids") => SemanticType::SetRef,
            ("note", "items") => SemanticType::TextList(512),
            ("workout", "people") => SemanticType::RefList(50),
            ("touch", "people") | ("event", "guests") => SemanticType::RefList(100),
            ("transaction", "splits") => SemanticType::Splits(50),
            (_, "tags") => SemanticType::EntityRef,
            _ => SemanticType::Text,
        },
        Ty::Text | Ty::NullableText | Ty::Object => {
            if decl.command == "person.save_contact_point" && name == "value" {
                SemanticType::ContactValue
            } else if name == "phone" || name.ends_with("_phone") {
                SemanticType::Phone
            } else if name == "email" || name.ends_with("_email") {
                SemanticType::Email
            } else if matches!(name, "starts" | "ends" | "occurred_at" | "remind_at")
                || name.ends_with("_at")
            {
                SemanticType::DateTime
            } else if matches!(
                name,
                "due" | "day" | "date" | "month" | "opening_on" | "posted_on"
            ) || name.ends_with("_on")
            {
                SemanticType::Date
            } else if name == "id"
                || name == "from"
                || name == "to"
                || name == "target"
                || name == "source"
                || name.ends_with("_id")
            {
                SemanticType::EntityRef
            } else {
                SemanticType::Text
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReferenceRole {
    Owner,
    ForeignKey,
    Edge,
    Members,
    Section,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reference {
    pub role: ReferenceRole,
    pub targets: &'static [&'static str],
}

#[must_use]
pub fn reference(op: &str, field: &str) -> Option<Reference> {
    use ReferenceRole::{Edge, ForeignKey, Members, Owner, Section};
    use centraid_vault::lookups::{CONTAINER_PARENT_KINDS, Kind, PARENT_KINDS};

    let kind = op.split('.').next().unwrap_or(op);
    let (role, targets): (_, &'static [&'static str]) = match (kind, field) {
        ("entity", "parent_id") => (Owner, &PARENT_KINDS),
        ("container", "parent_id") => (Owner, &CONTAINER_PARENT_KINDS),
        ("document", "parent_id")
            if matches!(op, "document" | "document.add" | "document.add/pdf") =>
        {
            (Owner, centraid_vault::commands::document::AUTHORED_PARENTS)
        }
        (_, "parent_id") => (Owner, Kind::parse(kind).map_or(&[][..], Kind::parent_kinds)),
        ("task", "section_id") => (Section, &["task_section"]),
        ("task", "next_id") => (ForeignKey, &["task"]),
        ("transaction", "other_id") => (ForeignKey, &["transaction"]),
        ("person", "from" | "into") => (ForeignKey, &["person"]),
        ("place", "from" | "into") => (ForeignKey, &["place"]),
        ("person" | "list", "list_id") => (Edge, &["list"]),
        ("task" | "task_list", "list_id") => (ForeignKey, &["task_list"]),
        (_, "account_id" | "from_account_id" | "to_account_id") => (ForeignKey, &["account"]),
        (_, "category_id") => (ForeignKey, &["category"]),
        (_, "person_id" | "target") => (ForeignKey, &["person"]),
        (_, "related_id") => (Edge, &["person"]),
        (_, "people" | "guests") => (Members, &["person"]),
        (_, "place_id") => (ForeignKey, &["place"]),
        (_, "note_id") => (ForeignKey, &["note"]),
        (_, "photo_id") => (ForeignKey, &["photo"]),
        (_, "album_id") => (Edge, &["album"]),
        ("entity" | "flag" | "tag", "id" | "ids") => return None,
        ("rule", "id" | "ids") => (ForeignKey, &["rule"]),
        (_, "id" | "ids") => {
            let index = Kind::parse(kind)? as usize;
            (ForeignKey, &Kind::CODES[index..=index])
        }
        _ => return None,
    };
    Some(Reference { role, targets })
}

/// Human-readable label for a proposal field pill.
#[must_use]
pub fn field_label(kind: &str, field_name: &str) -> &'static str {
    match field_name {
        "title" | "name" => "Title",
        "body" | "description" | "summary" | "note" => "Details",
        "starts" => "Starts",
        "ends" => "Ends",
        "due" => "Due",
        "posted_on" | "date" | "day" | "opening_on" => "Date",
        "month" => "Month",
        "remind_at" => "Remind at",
        "amount" => "Amount",
        "balance" => "Balance",
        "account_id" => "Account",
        "category_id" => "Category",
        "person_id" | "target" => "Person",
        "list_id" => "List",
        "parent_id" => match kind {
            "task" => "List or task",
            "note" | "notebook" => "Notebook",
            "document" | "folder" => "Folder",
            "event" => "Calendar",
            "goal" => "Account",
            "category" => "Category",
            _ => "Destination",
        },
        "section_id" => "Section",
        "album_id" => "Album",
        "id" | "ids" => "Item",
        "phone" => "Phone",
        "email" => "Email",
        "value" => "Value",
        "kind" | "channel" | "type" => "Type",
        "status" => "Status",
        "priority" => "Priority",
        "location" | "place" => "Location",
        "merchant" => "Merchant",
        "currency" => "Currency",
        "tag" | "tags" => "Tag",
        "guests" | "people" => "People",
        "rule" => "Repeats",
        "duration_min" | "moving_s" => "Duration",
        "distance_m" => "Distance",
        "shift" => "Shift",
        "notes" | "memo" => "Notes",
        "items" => "Items",
        _ => "Field",
    }
}

/// Human-readable question asked when a required proposal slot is missing or ambiguous.
#[must_use]
pub fn slot_prompt(kind: &str, field_name: &str) -> &'static str {
    match (kind, field_name) {
        (_, "starts") => "When does it start?",
        (_, "ends") => "When does it end?",
        (_, "due") => "When is it due?",
        (_, "remind_at") => "When should I remind you?",
        (_, "posted_on" | "date" | "day" | "opening_on") => "What date?",
        (_, "month") => "Which month?",
        (_, "amount") => "What is the amount?",
        (_, "balance") => "What is the balance?",
        (_, "account_id") => "Which account?",
        (_, "category_id") => "Which category?",
        (_, "person_id" | "target") => "Which person?",
        ("event", "parent_id") => "Which calendar?",
        ("task", "parent_id") => "Which list or task?",
        ("note" | "notebook", "parent_id") => "Which notebook?",
        ("document" | "folder", "parent_id") => "Which folder?",
        ("goal", "parent_id") => "Which account?",
        ("category", "parent_id") => "Which category?",
        (_, "parent_id") => "Where should it go?",
        (_, "list_id") => "Which list?",
        (_, "section_id") => "Which section?",
        (_, "album_id") => "Which album?",
        ("person", "title" | "name") => "What is their name?",
        ("task", "title" | "name") => "What should the task be called?",
        (_, "title" | "name") => "What should it be called?",
        (_, "body" | "description" | "summary" | "note") => "What should it say?",
        (_, "phone") => "What phone number?",
        (_, "email") => "What email address?",
        (_, "channel") => "How did you connect?",
        (_, "status") => "What status?",
        (_, "priority") => "What priority?",
        (_, "location" | "place") => "Where is it?",
        (_, "merchant") => "Which merchant?",
        (_, "currency") => "Which currency?",
        (_, "id" | "ids") => "Which item?",
        _ => "What should this be?",
    }
}
