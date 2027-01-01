//! THE ACTION TABLE: every vault command a member or the assistant intends, as an action
//! (app-plane section 4). Each row's input is the vault command's own, typed; the registry test
//! holds each field to the command's schema and each row to the rules of the catalogue.

use centraid_vault::commands::flag::Flag;
use centraid_vault::lookups;

use crate::action::ChatInput::{
    AppOnly, Argument, Ask, Defaulted, Precondition, Provenance, Selection,
};
use crate::action::Planner::{InApp, Write};
use crate::action::SemanticType::{
    ContactValue, Date, DateTime, Email, EntityRef, Enum, RefList, SetRef, Splits, TextList,
};
use crate::action::{
    ActionDecl, ArgumentRule, Field, Handoff, Scope, Ty, act, mint, mint_req, opt, req, screen,
};

const NOTE_ITEMS: &[Field] = &[
    req("id", Ty::Text).typed(EntityRef).chat(Argument),
    opt("expected_rev", Ty::Int).chat(Precondition),
    req("items", Ty::List).typed(TextList(512)).chat(Argument),
];

const fn restore_repeat(qualifier: &'static str, inverse: &'static str) -> ActionDecl {
    const INPUT: &[Field] = &[req("expected_rev", Ty::Int), req("id", Ty::Text)];
    act(
        InApp,
        "transaction",
        "restore_repeat",
        "transaction.restore_repeat",
        INPUT,
    )
    .q(qualifier)
    .pair(inverse)
    .hand(Handoff::Open)
}

const ACCOUNT_EDIT: &[Field] = &[
    opt("currency", Ty::Text).chat(Argument),
    opt("expected_rev", Ty::Int).chat(Precondition),
    opt("external_ref", Ty::NullableText).chat(Provenance),
    req("id", Ty::Text).typed(EntityRef).chat(Argument),
    opt("on_budget", Ty::Bool).chat(Argument),
    opt("opening", Ty::Text).money().chat(Argument),
    opt("opening_owed", Ty::Bool).chat(Argument),
    opt("opening_on", Ty::NullableText)
        .typed(Date)
        .chat(Argument),
    opt("title", Ty::Text).chat(Argument),
    opt("type", Ty::Text)
        .typed(Enum(&lookups::AccountType::CODES))
        .chat(Argument),
];

enum FlagChange {
    Set,
    Clear,
}

const fn flag(flag: Flag, change: FlagChange) -> ActionDecl {
    const INPUT: &[Field] = &[
        req(
            "flag",
            Ty::OneOf(&[Flag::Starred.as_str(), Flag::Archived.as_str()]),
        ),
        opt("id", Ty::Text).typed(EntityRef).chat(Ask),
        opt("ids", Ty::List).chat(Selection),
    ];
    let (verb, command) = match change {
        FlagChange::Set => ("set", "flag.set"),
        FlagChange::Clear => ("clear", "flag.clear"),
    };
    let (word, inverse) = match (flag, change) {
        (Flag::Starred, FlagChange::Set) => ("star", "flag.clear/starred"),
        (Flag::Starred, FlagChange::Clear) => ("unstar", "flag.set/starred"),
        (Flag::Archived, FlagChange::Set) => ("archive", "flag.clear/archived"),
        (Flag::Archived, FlagChange::Clear) => ("unarchive", "flag.set/archived"),
    };
    let action = act(Write, "flag", verb, command, INPUT)
        .q(flag.as_str())
        .set()
        .pair(inverse);
    match flag {
        Flag::Starred => action
            .say(
                word,
                &["document", "locker_item", "note", "person", "photo", "task"],
            )
            .fixed(&[("flag", "\"starred\"")]),
        Flag::Archived => action
            .say(word, &["locker_item", "account", "category", "photo"])
            .fixed(&[("flag", "\"archived\"")]),
    }
}

pub const ACTIONS: &[ActionDecl] = &[
    act(
        InApp,
        "widget",
        "add",
        "widget.add",
        &[
            mint("id"),
            req("recipe", Ty::Object),
            req("title", Ty::Text),
        ],
    )
    .pair("entity.trash")
    .hand(Handoff::Open),
    act(
        InApp,
        "widget",
        "edit",
        "widget.edit",
        &[
            req("expected_rev", Ty::Int),
            req("id", Ty::Text),
            req("recipe", Ty::Object),
            req("title", Ty::Text),
        ],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "goal",
        "add",
        "goal.add",
        &[
            req("parent_id", Ty::Text),
            opt("by_day", Ty::NullableText),
            req("currency", Ty::Text),
            mint_req("id"),
            opt("monthly", Ty::Text).money(),
            req("starting", Ty::Text).money(),
            req("target", Ty::Text).money(),
            req("title", Ty::Text),
        ],
    )
    .pair("entity.trash")
    .hand(Handoff::Open),
    act(
        InApp,
        "goal",
        "edit",
        "goal.edit",
        &[
            req("parent_id", Ty::Text),
            opt("by_day", Ty::NullableText),
            req("currency", Ty::Text),
            opt("expected_rev", Ty::Int),
            req("id", Ty::Text),
            opt("monthly", Ty::Text).money(),
            req("starting", Ty::Text).money(),
            req("target", Ty::Text).money(),
            req("title", Ty::Text),
        ],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "goal",
        "record",
        "goal.record",
        &[
            req("amount", Ty::Text).money(),
            req("flow", Ty::OneOf(&centraid_vault::commands::money::FLOWS)),
            req("day", Ty::Text),
            req("entry_id", Ty::Text),
            opt("expected_rev", Ty::Int),
            req("id", Ty::Text),
        ],
    )
    .hand(Handoff::Open),
    act(
        Write,
        "account",
        "add",
        "account.add",
        &[
            opt("currency", Ty::Text).chat(Argument),
            opt("external_ref", Ty::Text).chat(Provenance),
            mint("id"),
            opt("on_budget", Ty::Bool).chat(Argument),
            opt("opening", Ty::Text).money().chat(Argument),
            opt("opening_owed", Ty::Bool).chat(Argument),
            opt("opening_on", Ty::NullableText)
                .typed(Date)
                .chat(Argument),
            req("title", Ty::Text).chat(Argument),
            req("type", Ty::Text)
                .typed(Enum(&lookups::AccountType::CODES))
                .chat(Argument),
        ],
    )
    .pair("entity.trash")
    .say("create", &["account"]),
    act(Write, "account", "edit", "account.edit", ACCOUNT_EDIT)
        .pair("account.edit")
        .say("edit", &["account"]),
    act(InApp, "account", "edit", "account.edit", ACCOUNT_EDIT)
        .q("currency")
        .pair("account.edit/currency")
        .outlined()
        .hand(Handoff::Destructive),
    act(
        InApp,
        "account",
        "set_loan",
        "account.set_loan",
        &[
            opt("clear", Ty::Bool),
            req("expected_rev", Ty::Int),
            req("id", Ty::Text),
            opt("terms", Ty::Object),
        ],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "transaction",
        "pay_loan",
        "transaction.pay_loan",
        &[
            req("expected_owed", Ty::Text).money(),
            req("expected_rev", Ty::Int),
            opt("extra", Ty::Text).money(),
            req("id", Ty::Text),
            req("posted_on", Ty::Text),
        ],
    )
    .pair("transaction.undo_loan_payment/pay")
    .hand(Handoff::Open),
    act(
        InApp,
        "transaction",
        "import_loan_payment",
        "transaction.import_loan_payment",
        &[
            req("expected_rev", Ty::Int),
            req("id", Ty::Text),
            req("inflow_id", Ty::Text),
            req("interest_id", Ty::Text),
            req("month", Ty::Text),
            req("outflow_id", Ty::Text),
        ],
    )
    .pair("transaction.undo_loan_payment/import")
    .hand(Handoff::Open),
    act(
        InApp,
        "transaction",
        "undo_loan_payment",
        "transaction.undo_loan_payment",
        &[
            req("expected_rev", Ty::Int),
            req("id", Ty::Text),
            req("month", Ty::Text),
            req("outflow_id", Ty::Text),
        ],
    )
    .q("pay")
    .pair("transaction.pay_loan")
    .hand(Handoff::Open),
    act(
        InApp,
        "transaction",
        "undo_loan_payment",
        "transaction.undo_loan_payment",
        &[
            req("expected_rev", Ty::Int),
            req("id", Ty::Text),
            req("month", Ty::Text),
            req("outflow_id", Ty::Text),
        ],
    )
    .q("import")
    .pair("transaction.import_loan_payment")
    .hand(Handoff::Open),
    act(
        Write,
        "budget",
        "set",
        "budget.set",
        &[
            opt("amount", Ty::NullableText).money().chat(Argument),
            opt("carry", Ty::Bool).chat(Argument),
            req("category_id", Ty::Text).typed(EntityRef).chat(Argument),
            opt("currency", Ty::Text).chat(Argument),
            req("month", Ty::Text).typed(Date).chat(Argument),
        ],
    )
    .arguments(ArgumentRule::AtLeastOne(&["amount", "carry"]))
    .pair("budget.set")
    .say("edit", &["budget"]),
    act(
        Write,
        "category",
        "add",
        "category.add",
        &[
            mint("id"),
            opt("parent_id", Ty::Text).typed(EntityRef).chat(Argument),
            req("title", Ty::Text).chat(Argument),
        ],
    )
    .pair("entity.purge")
    .say("create", &["category"]),
    act(
        Write,
        "category",
        "delete",
        "category.delete",
        &[req("id", Ty::Text).typed(EntityRef).chat(Argument)],
    )
    .irreversible()
    .outlined()
    .hand(Handoff::Destructive),
    act(
        Write,
        "checkpoint",
        "add",
        "checkpoint.add",
        &[
            req("account_id", Ty::Text).typed(EntityRef).chat(Argument),
            req("balance", Ty::NullableText).money().chat(Argument),
            req("day", Ty::Text).typed(Date).chat(Defaulted),
        ],
    )
    .here(&[Scope::Account])
    .pair("checkpoint.add")
    .say("log", &["account"]),
    act(
        InApp,
        "transaction",
        "add_repeat",
        "transaction.add_repeat",
        &[
            req("account_id", Ty::Text),
            mint_req("id"),
            opt("source_id", Ty::NullableText),
            req("term", Ty::Object),
            opt("to_account_id", Ty::NullableText),
        ],
    )
    .pair("transaction.restore_repeat/add")
    .hand(Handoff::Open),
    act(
        InApp,
        "transaction",
        "edit_repeat",
        "transaction.edit_repeat",
        &[
            req("expected_rev", Ty::Int),
            req("id", Ty::Text),
            req("term", Ty::Object),
        ],
    )
    .pair("transaction.restore_repeat/edit")
    .hand(Handoff::Open),
    act(
        InApp,
        "transaction",
        "stop_repeat",
        "transaction.stop_repeat",
        &[req("expected_rev", Ty::Int), req("id", Ty::Text)],
    )
    .pair("transaction.restore_repeat/stop")
    .hand(Handoff::Open),
    act(
        InApp,
        "transaction",
        "respond_repeat",
        "transaction.respond_repeat",
        &[
            req("day", Ty::Text),
            req("decision", Ty::OneOf(&["add", "change", "skip"])),
            req("expected_rev", Ty::Int),
            req("id", Ty::Text),
            opt("payment", Ty::Object),
        ],
    )
    .pair("transaction.restore_repeat/respond")
    .hand(Handoff::Open),
    act(
        InApp,
        "transaction",
        "apply_repeat",
        "transaction.apply_repeat",
        &[req("expected_rev", Ty::Int), req("id", Ty::Text)],
    )
    .pair("transaction.restore_repeat/apply")
    .hand(Handoff::Open),
    act(
        InApp,
        "transaction",
        "import_repeat",
        "transaction.import_repeat",
        &[req("item", Ty::Object)],
    )
    .pair("transaction.restore_repeat/import")
    .hand(Handoff::Open),
    restore_repeat("add", "transaction.add_repeat"),
    restore_repeat("edit", "transaction.edit_repeat"),
    restore_repeat("stop", "transaction.stop_repeat"),
    restore_repeat("respond", "transaction.respond_repeat"),
    restore_repeat("apply", "transaction.apply_repeat"),
    restore_repeat("import", "transaction.import_repeat"),
    act(
        Write,
        "rule",
        "add",
        "rule.add",
        &[
            opt("account_id", Ty::NullableText)
                .typed(EntityRef)
                .chat(Argument),
            opt("action_json", Ty::Object).chat(AppOnly),
            opt("category_id", Ty::NullableText)
                .typed(EntityRef)
                .chat(Ask),
            opt("display_name", Ty::NullableText).chat(Argument),
            opt("enabled", Ty::Bool).chat(AppOnly),
            mint("id"),
            req("match_mode", Ty::OneOf(&lookups::RuleMatchMode::CODES)).chat(Argument),
            opt("max", Ty::NullableText).money().chat(AppOnly),
            opt("min", Ty::NullableText).money().chat(AppOnly),
            opt("position", Ty::Num).chat(AppOnly),
            opt("scope", Ty::OneOf(&lookups::RULE_SCOPE)).chat(AppOnly),
            req("match_text", Ty::Text).chat(Argument),
        ],
    )
    .here(&[Scope::Account])
    .pair("rule.delete")
    .say("create", &["rule"]),
    act(
        Write,
        "rule",
        "edit",
        "rule.edit",
        &[
            opt("account_id", Ty::NullableText)
                .typed(EntityRef)
                .chat(Argument),
            opt("action_json", Ty::Object).chat(AppOnly),
            opt("category_id", Ty::NullableText)
                .typed(EntityRef)
                .chat(Argument),
            opt("display_name", Ty::NullableText).chat(Argument),
            opt("enabled", Ty::Bool).chat(Argument),
            opt("expected_current", Ty::Object).chat(Precondition),
            req("id", Ty::Text).typed(EntityRef).chat(Argument),
            opt("match_mode", Ty::OneOf(&lookups::RuleMatchMode::CODES)).chat(Argument),
            opt("max", Ty::NullableText).money().chat(AppOnly),
            opt("min", Ty::NullableText).money().chat(AppOnly),
            opt("position", Ty::Num).chat(AppOnly),
            opt("scope", Ty::OneOf(&lookups::RULE_SCOPE)).chat(AppOnly),
            opt("match_text", Ty::Text).chat(Argument),
        ],
    )
    .pair("rule.edit")
    .say("edit", &["rule"]),
    act(
        Write,
        "rule",
        "delete",
        "rule.delete",
        &[req("id", Ty::Text).typed(EntityRef).chat(Argument)],
    )
    .pair("rule.add")
    .say("delete", &["rule"]),
    act(
        InApp,
        "rule",
        "apply",
        "rule.apply",
        &[
            opt("id", Ty::Text),
            opt("overwrite", Ty::Bool),
            opt("scope", Ty::OneOf(&lookups::RULE_SCOPE)),
        ],
    )
    .hand(Handoff::Open),
    act(
        Write,
        "transaction",
        "add",
        "transaction.add",
        &[
            req("account_id", Ty::Text).typed(EntityRef).chat(Defaulted),
            req("amount", Ty::Text).money().chat(Argument),
            req("flow", Ty::OneOf(&centraid_vault::commands::money::FLOWS)).chat(Argument),
            opt("arrived_label", Ty::Text).chat(Provenance),
            opt("arrived_via", Ty::OneOf(&["csv"])).chat(Provenance),
            opt("category_id", Ty::Text).typed(EntityRef).chat(Argument),
            opt("check_number", Ty::NullableText).chat(AppOnly),
            mint("id"),
            opt("memo", Ty::Text).chat(Argument),
            opt("original_amount", Ty::Text).money().chat(Provenance),
            opt("original_currency", Ty::Text).chat(Provenance),
            req("posted_on", Ty::Text).typed(Date).chat(Defaulted),
            opt("splits", Ty::List).chat(AppOnly),
            opt("status", Ty::OneOf(&lookups::TXN_INPUT_STATUS)).chat(AppOnly),
            opt("title", Ty::Text).chat(Ask),
            opt("value_date", Ty::NullableText).chat(AppOnly),
        ],
    )
    .here(&[Scope::Account, Scope::Day, Scope::Person])
    .with(&["edge.add"])
    .pair("entity.trash")
    .say("create", &["transaction"]),
    act(
        InApp,
        "transaction",
        "import",
        "transaction.import",
        &[
            req("account_id", Ty::Text),
            req("rows", Ty::List),
            opt("layout", Ty::Object),
            opt("checkpoint", Ty::Object),
        ],
    )
    .here(&[Scope::Account])
    .pair("entity.trash")
    .say("import", &["transactions"])
    .hand(Handoff::PickFile),
    act(
        Write,
        "transaction",
        "edit",
        "transaction.edit",
        &[
            opt("account_id", Ty::Text).typed(EntityRef).chat(Argument),
            opt("amount", Ty::Text).money().chat(Argument),
            opt("flow", Ty::OneOf(&centraid_vault::commands::money::FLOWS)).chat(Argument),
            opt("check_number", Ty::NullableText).chat(AppOnly),
            opt("expected_rev", Ty::Int).chat(Precondition),
            req("id", Ty::Text).typed(EntityRef).chat(Argument),
            opt("memo", Ty::NullableText).chat(Argument),
            opt("original_amount", Ty::NullableText)
                .money()
                .chat(Provenance),
            opt("original_currency", Ty::NullableText).chat(Provenance),
            opt("posted_on", Ty::Text).typed(Date).chat(Argument),
            opt("splits", Ty::List).chat(AppOnly),
            opt("status", Ty::OneOf(&lookups::TXN_INPUT_STATUS)).chat(AppOnly),
            opt("title", Ty::Text).chat(Argument),
            opt("value_date", Ty::NullableText).chat(AppOnly),
        ],
    )
    .say("edit", &["transaction"]),
    act(
        Write,
        "transaction",
        "categorize",
        "transaction.categorize",
        &[
            req("category_id", Ty::NullableText)
                .typed(EntityRef)
                .chat(Argument),
            opt("expected_rev", Ty::Int).chat(Precondition),
            screen("expected_unfiled", Ty::Object),
            req("ids", Ty::List).typed(SetRef).chat(Argument),
        ],
    )
    .set()
    .say("categorize", &["transaction"]),
    act(
        Write,
        "transaction",
        "split",
        "transaction.split",
        &[
            opt("expected_rev", Ty::Int).chat(Precondition),
            req("id", Ty::Text).typed(EntityRef).chat(Argument),
            req("splits", Ty::List).typed(Splits(50)).chat(Argument),
        ],
    )
    .say_q("edit", &["transaction"], "split"),
    act(
        InApp,
        "transaction",
        "transfer",
        "transaction.transfer",
        &[
            req("account_id", Ty::Text),
            req("amount", Ty::Text).money(),
            opt("from_rev", Ty::Int),
            mint_req("id"),
            opt("memo", Ty::Text),
            req("other_id", Ty::Text),
            req("posted_on", Ty::Text),
            opt("title", Ty::Text),
            req("to_account_id", Ty::Text),
            opt("to_amount", Ty::Text).money(),
            opt("to_rev", Ty::Int),
        ],
    )
    .pair("entity.trash")
    .hand(Handoff::Open),
    act(
        Write,
        "transaction",
        "link_transfer",
        "transaction.link_transfer",
        &[
            req("id", Ty::Text).typed(EntityRef).chat(Argument),
            req("other_id", Ty::Text).typed(EntityRef).chat(Argument),
        ],
    )
    .pair("transaction.unlink_transfer")
    .hand(Handoff::Open),
    act(
        Write,
        "transaction",
        "unlink_transfer",
        "transaction.unlink_transfer",
        &[req("id", Ty::Text).typed(EntityRef).chat(Argument)],
    )
    .pair("transaction.link_transfer")
    .say_q("unlink", &["transaction"], "transfer"),
    act(
        InApp,
        "transaction",
        "confirm_match",
        "transaction.confirm_match",
        &[req("hand_id", Ty::Text), req("statement_id", Ty::Text)],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "transaction",
        "dismiss_match",
        "transaction.dismiss_match",
        &[req("hand_id", Ty::Text), req("statement_id", Ty::Text)],
    )
    .pair("transaction.reconsider_match")
    .hand(Handoff::Open),
    act(
        InApp,
        "transaction",
        "reconsider_match",
        "transaction.reconsider_match",
        &[req("hand_id", Ty::Text), req("statement_id", Ty::Text)],
    )
    .pair("transaction.dismiss_match")
    .hand(Handoff::Open),
    act(
        InApp,
        "transaction",
        "export_csv",
        "transaction.export_csv",
        &[
            opt("account_id", Ty::NullableText),
            opt("transaction_id", Ty::NullableText),
            opt("day", Ty::NullableText),
        ],
    )
    .irreversible()
    .owner()
    .hand(Handoff::OwnerCheck),
    act(
        InApp,
        "transaction",
        "export_json",
        "transaction.export_json",
        &[
            opt("account_id", Ty::NullableText),
            opt("include_trashed", Ty::Bool),
        ],
    )
    .irreversible()
    .owner()
    .hand(Handoff::OwnerCheck),
    act(
        Write,
        "container",
        "add",
        "container.add",
        &[
            opt("color", Ty::NullableText).chat(Argument),
            opt("icon", Ty::NullableText).chat(Argument),
            mint("id"),
            req("kind", Ty::OneOf(&lookups::CONTAINER_KIND)).chat(Argument),
            opt("parent_id", Ty::NullableText)
                .typed(EntityRef)
                .chat(Argument),
            opt("position", Ty::Num).chat(AppOnly),
            req("title", Ty::Text).chat(Argument),
        ],
    )
    .here(&[Scope::Home])
    .pair("entity.trash")
    .say("create", &["folder", "notebook", "album", "task_list"]),
    act(
        InApp,
        "container",
        "edit",
        "container.edit",
        &[
            opt("color", Ty::NullableText),
            opt("expected_rev", Ty::Int),
            opt("icon", Ty::NullableText),
            req("id", Ty::Text),
            opt("parent_id", Ty::NullableText),
            opt("position", Ty::Num),
            opt("title", Ty::Text),
        ],
    )
    .say("edit", &["folder", "notebook", "album", "task_list"]),
    act(
        Write,
        "album",
        "set_cover",
        "album.set_cover",
        &[
            req("id", Ty::Text).typed(EntityRef).chat(Argument),
            opt("photo_id", Ty::NullableText)
                .typed(EntityRef)
                .chat(Argument),
        ],
    )
    .say_q("edit", &["album"], "cover"),
    act(
        Write,
        "entity",
        "trash",
        "entity.trash",
        &[
            opt("id", Ty::Text).typed(EntityRef).chat(Ask),
            opt("ids", Ty::List).chat(Selection),
        ],
    )
    .set()
    .pair("entity.restore")
    .say(
        "delete",
        &[
            "event",
            "document",
            "workout",
            "locker_item",
            "transaction",
            "note",
            "photo",
            "task",
            "person",
            "folder",
            "notebook",
            "album",
            "task_list",
            "account",
            "category",
        ],
    ),
    act(
        Write,
        "entity",
        "restore",
        "entity.restore",
        &[
            opt("id", Ty::Text).typed(EntityRef).chat(Ask),
            opt("ids", Ty::List).chat(Selection),
        ],
    )
    .set()
    .pair("entity.trash")
    .say(
        "restore",
        &[
            "event",
            "document",
            "workout",
            "locker_item",
            "transaction",
            "note",
            "photo",
            "task",
            "person",
            "folder",
            "notebook",
            "album",
            "task_list",
            "account",
        ],
    ),
    act(
        Write,
        "entity",
        "move",
        "entity.move",
        &[
            opt("id", Ty::Text).typed(EntityRef).chat(Ask),
            opt("ids", Ty::List).chat(Selection),
            opt("parent_id", Ty::NullableText)
                .typed(EntityRef)
                .chat(Argument),
        ],
    )
    .set()
    .say_q(
        "edit",
        &[
            "event", "note", "document", "task", "person", "folder", "notebook",
        ],
        "move",
    ),
    act(
        InApp,
        "entity",
        "retitle",
        "entity.retitle",
        &[
            opt("expected_rev", Ty::Int),
            req("id", Ty::Text),
            req("title", Ty::Text),
        ],
    )
    .say_q(
        "edit",
        &[
            "event",
            "document",
            "workout",
            "locker_item",
            "transaction",
            "note",
            "photo",
            "task",
            "person",
            "folder",
            "notebook",
            "album",
            "task_list",
            "account",
        ],
        "title",
    ),
    act(
        Write,
        "entity",
        "purge",
        "entity.purge",
        &[req("id", Ty::Text).typed(EntityRef).chat(Argument)],
    )
    .irreversible()
    .outlined()
    .hand(Handoff::Destructive),
    act(
        Write,
        "entity",
        "empty_trash",
        "entity.empty_trash",
        &[
            opt("after", Ty::Text).chat(AppOnly),
            opt("defer_collect", Ty::Bool).chat(AppOnly),
            opt("due_only", Ty::Bool).chat(AppOnly),
            opt("kind", Ty::Text)
                .typed(Enum(&[
                    "task",
                    "note",
                    "document",
                    "photo",
                    "person",
                    "transaction",
                    "account",
                ]))
                .chat(Argument),
            opt("kinds", Ty::List).chat(AppOnly),
            opt("limit", Ty::Int).chat(AppOnly),
            opt("with_kind", Ty::Text).chat(AppOnly),
        ],
    )
    .irreversible()
    .outlined()
    .hand(Handoff::Destructive),
    flag(Flag::Starred, FlagChange::Set),
    flag(Flag::Archived, FlagChange::Set),
    flag(Flag::Starred, FlagChange::Clear),
    flag(Flag::Archived, FlagChange::Clear),
    act(
        Write,
        "tag",
        "add",
        "tag.add",
        &[
            screen("expected_tag", Ty::NullableText),
            opt("id", Ty::Text).typed(EntityRef).chat(Ask),
            opt("ids", Ty::List).chat(Selection),
            req("label", Ty::Text).chat(Argument),
        ],
    )
    .set()
    .pair("tag.remove")
    .say(
        "tag",
        &[
            "person",
            "event",
            "task",
            "workout",
            "note",
            "document",
            "photo",
            "account",
            "transaction",
            "locker_item",
        ],
    ),
    act(
        Write,
        "tag",
        "remove",
        "tag.remove",
        &[
            screen("expected_tag", Ty::NullableText),
            opt("id", Ty::Text).typed(EntityRef).chat(Ask),
            opt("ids", Ty::List).chat(Selection),
            req("label", Ty::Text).chat(Argument),
        ],
    )
    .set()
    .pair("tag.add")
    .say(
        "untag",
        &[
            "person",
            "event",
            "task",
            "workout",
            "note",
            "document",
            "photo",
            "account",
            "transaction",
            "locker_item",
        ],
    ),
    act(
        InApp,
        "edge",
        "add",
        "edge.add",
        &[
            opt("anchor", Ty::Object),
            req("from", Ty::Text),
            opt("label", Ty::NullableText),
            opt("position", Ty::Num),
            req(
                "rel",
                Ty::OneOf(&[
                    "contains", "tagged", "about", "attached", "with", "related", "depicts",
                ]),
            ),
            req("to", Ty::Text),
        ],
    )
    .pair("edge.remove")
    .hand(Handoff::Open),
    act(
        InApp,
        "edge",
        "add",
        "edge.add",
        &[
            opt("anchor", Ty::Object),
            req("from", Ty::Text),
            opt("label", Ty::NullableText),
            opt("position", Ty::Num),
            req(
                "rel",
                Ty::OneOf(&[
                    "contains", "tagged", "about", "attached", "with", "related", "depicts",
                ]),
            ),
            req("to", Ty::Text),
        ],
    )
    .q("contains")
    .pair("edge.remove/contains")
    .say("add_to", &["photo"])
    .fixed(&[("rel", "\"contains\"")]),
    act(
        InApp,
        "edge",
        "remove",
        "edge.remove",
        &[
            req("from", Ty::Text),
            opt("label", Ty::NullableText),
            req(
                "rel",
                Ty::OneOf(&[
                    "contains", "tagged", "about", "attached", "with", "related", "depicts",
                ]),
            ),
            req("to", Ty::Text),
        ],
    )
    .pair("edge.add")
    .hand(Handoff::Open),
    act(
        InApp,
        "edge",
        "remove",
        "edge.remove",
        &[
            req("from", Ty::Text),
            opt("label", Ty::NullableText),
            req(
                "rel",
                Ty::OneOf(&[
                    "contains", "tagged", "about", "attached", "with", "related", "depicts",
                ]),
            ),
            req("to", Ty::Text),
        ],
    )
    .q("contains")
    .pair("edge.add/contains")
    .say("remove_from", &["photo"])
    .fixed(&[("rel", "\"contains\"")]),
    act(
        InApp,
        "edge",
        "move",
        "edge.move",
        &[
            req("from", Ty::Text),
            req("position", Ty::Num),
            req("to", Ty::Text),
        ],
    )
    .pair("edge.move")
    .hand(Handoff::Open),
    act(
        InApp,
        "link",
        "add",
        "link.add",
        &[
            req("a", Ty::Text),
            req("b", Ty::Text),
            opt("more", Ty::List),
        ],
    )
    .pair("link.remove")
    .say(
        "link",
        &[
            "event",
            "document",
            "workout",
            "locker_item",
            "transaction",
            "note",
            "photo",
            "task",
            "person",
        ],
    ),
    act(
        InApp,
        "link",
        "remove",
        "link.remove",
        &[
            req("a", Ty::Text),
            req("b", Ty::Text),
            opt("more", Ty::List),
        ],
    )
    .pair("link.add")
    .say(
        "unlink",
        &[
            "event",
            "document",
            "workout",
            "locker_item",
            "transaction",
            "note",
            "photo",
            "task",
            "person",
        ],
    ),
    act(
        InApp,
        "link",
        "add_mention",
        "link.add_mention",
        &[req("source", Ty::Text), req("target", Ty::Text)],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "link",
        "remove_mention",
        "link.remove_mention",
        &[req("source", Ty::Text), req("target", Ty::Text)],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "photo",
        "mark_gone",
        "photo.mark_gone",
        &[req("ids", Ty::List)],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "photo",
        "keep_here",
        "photo.keep_here",
        &[req("ids", Ty::List)],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "concept",
        "merge",
        "concept.merge",
        &[
            req("from", Ty::Text),
            req("into", Ty::Text),
            opt("budget_choices", Ty::List),
        ],
    )
    .irreversible()
    .outlined()
    .hand(Handoff::Destructive),
    act(
        InApp,
        "history",
        "keep_version",
        "history.keep_version",
        &[req("fields", Ty::Object), req("id", Ty::Text)],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "history",
        "restore_version",
        "history.restore_version",
        &[req("id", Ty::Text), req("seq", Ty::Int)],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "vault",
        "rename",
        "vault.rename",
        &[req("name", Ty::Text)],
    )
    .pair("vault.rename")
    .hand(Handoff::Open),
    act(InApp, "vault", "export_all", "vault.export_all", &[])
        .irreversible()
        .owner()
        .hand(Handoff::OwnerCheck),
    act(
        Write,
        "event",
        "add",
        "event.add",
        &[
            opt("arrived_label", Ty::Text).chat(Provenance),
            opt("arrived_via", Ty::OneOf(&lookups::ARRIVAL_VIA)).chat(Provenance),
            opt("attachments", Ty::List).chat(AppOnly),
            opt("availability", Ty::OneOf(&lookups::EVENT_AVAILABILITY)).chat(AppOnly),
            opt("busy", Ty::Bool).chat(AppOnly),
            opt("parent_id", Ty::Text).typed(EntityRef).chat(Argument),
            opt("conference_url", Ty::NullableText).chat(Argument),
            opt("description", Ty::NullableText).chat(Argument),
            opt("ends", Ty::NullableText)
                .typed(DateTime)
                .interval()
                .chat(Argument),
            opt("guests", Ty::List).typed(RefList(100)).chat(Argument),
            mint("id"),
            opt("lat", Ty::Num).chat(AppOnly),
            opt("location", Ty::NullableText).chat(Argument),
            opt("lon", Ty::Num).chat(AppOnly),
            opt("place_id", Ty::NullableText)
                .typed(EntityRef)
                .chat(Argument),
            opt("reminders", Ty::List).chat(AppOnly),
            opt("rule", Ty::NullableText).chat(Argument),
            req("starts", Ty::Text).typed(DateTime).chat(Argument),
            opt("status", Ty::OneOf(&lookups::EventStatus::CODES)).chat(Argument),
            opt("timing", Ty::OneOf(&["zoned", "floating", "all-day"])).chat(AppOnly),
            req("title", Ty::Text).chat(Argument),
            opt("travel_min", Ty::Int).unit("min").chat(Argument),
            opt("url", Ty::NullableText).chat(Argument),
            opt("zone", Ty::NullableText).chat(AppOnly),
        ],
    )
    .here(&[Scope::Home, Scope::Day, Scope::Person])
    .with(&["edge.add"])
    .pair("entity.trash")
    .say("create", &["event"]),
    act(
        InApp,
        "event",
        "add",
        "event.add",
        &[
            opt("arrived_label", Ty::Text),
            opt("arrived_via", Ty::OneOf(&lookups::ARRIVAL_VIA)),
            opt("attachments", Ty::List),
            opt("availability", Ty::OneOf(&lookups::EVENT_AVAILABILITY)),
            opt("busy", Ty::Bool),
            opt("parent_id", Ty::Text),
            opt("conference_url", Ty::NullableText),
            opt("description", Ty::NullableText),
            opt("ends", Ty::NullableText),
            opt("guests", Ty::List),
            mint("id"),
            opt("lat", Ty::Num),
            opt("location", Ty::NullableText),
            opt("lon", Ty::Num),
            opt("place_id", Ty::NullableText),
            opt("reminders", Ty::List),
            opt("rule", Ty::NullableText),
            req("starts", Ty::Text),
            opt("status", Ty::OneOf(&lookups::EventStatus::CODES)),
            opt("timing", Ty::OneOf(&["zoned", "floating", "all-day"])),
            req("title", Ty::Text),
            opt("travel_min", Ty::Int),
            opt("url", Ty::NullableText),
            opt("zone", Ty::NullableText),
        ],
    )
    .q("ics")
    .here(&[Scope::Home])
    .pair("entity.trash")
    .hand(Handoff::PickFile),
    act(
        InApp,
        "event",
        "import_ics",
        "event.import_ics",
        &[
            opt("parent_id", Ty::Text),
            req("events", Ty::List),
            req("arrived_label", Ty::Text),
            req("arrived_via", Ty::OneOf(&["ics"])),
            opt("rejected", Ty::Int),
            opt("dry_run", Ty::Bool),
        ],
    )
    .here(&[Scope::Home])
    .say("import", &["events"])
    .pair("entity.trash")
    .hand(Handoff::PickFile),
    act(
        InApp,
        "event",
        "set_new_alerts",
        "event.set_new_alerts",
        &[
            req("timed", Ty::Int),
            req("all_day", Ty::Int),
            req("calendars", Ty::List),
        ],
    )
    .pair("event.set_new_alerts")
    .hand(Handoff::Open),
    act(
        Write,
        "event",
        "add_guest",
        "event.add_guest",
        &[
            opt("address", Ty::Text).typed(Email).chat(Argument),
            req("id", Ty::Text).typed(EntityRef).chat(Argument),
            opt("name", Ty::NullableText).chat(Argument),
            opt("organizer", Ty::Bool).chat(AppOnly),
            opt("person_id", Ty::Text).typed(EntityRef).chat(Argument),
            opt("role", Ty::OneOf(&lookups::GuestRole::CODES)).chat(AppOnly),
            opt("status", Ty::OneOf(&lookups::GuestStatus::CODES)).chat(AppOnly),
        ],
    )
    .say_q("edit", &["event"], "guest"),
    act(
        Write,
        "event",
        "edit",
        "event.edit",
        &[
            opt("attachments", Ty::List).chat(AppOnly),
            opt("availability", Ty::OneOf(&lookups::EVENT_AVAILABILITY)).chat(AppOnly),
            opt("busy", Ty::Bool).chat(AppOnly),
            opt("conference_url", Ty::NullableText).chat(Argument),
            opt("description", Ty::NullableText).chat(Argument),
            opt("ends", Ty::NullableText)
                .typed(DateTime)
                .interval()
                .chat(Argument),
            opt("expected_rev", Ty::Int).chat(Precondition),
            opt("guests", Ty::List).typed(RefList(100)).chat(Argument),
            req("id", Ty::Text).typed(EntityRef).chat(Argument),
            screen("inline", Ty::Bool),
            opt("lat", Ty::Num).chat(AppOnly),
            opt("location", Ty::NullableText).chat(Argument),
            opt("lon", Ty::Num).chat(AppOnly),
            opt("place_id", Ty::NullableText)
                .typed(EntityRef)
                .chat(Argument),
            opt("reminders", Ty::List).chat(AppOnly),
            opt("rule", Ty::NullableText).chat(Argument),
            opt("starts", Ty::Text)
                .typed(DateTime)
                .interval()
                .chat(Argument),
            opt("status", Ty::OneOf(&lookups::EventStatus::CODES)).chat(Argument),
            opt("timing", Ty::OneOf(&["zoned", "floating", "all-day"])).chat(AppOnly),
            opt("title", Ty::Text).chat(Argument),
            opt("travel_min", Ty::Int).unit("min").chat(Argument),
            opt("url", Ty::NullableText).chat(Argument),
            opt("zone", Ty::NullableText).chat(AppOnly),
        ],
    )
    .say("edit", &["event"]),
    act(
        InApp,
        "event",
        "edit_occurrence",
        "event.edit_occurrence",
        &[
            req("action", Ty::OneOf(&["skip", "override", "restore"])),
            opt("conference_url", Ty::NullableText),
            opt("description", Ty::NullableText),
            opt("ends", Ty::NullableText),
            opt("expected_rev", Ty::Int),
            opt("expected_current", Ty::Object),
            req("id", Ty::Text),
            opt("lat", Ty::Num),
            opt("location", Ty::NullableText),
            opt("lon", Ty::Num),
            req("original_start", Ty::Text),
            opt("preserve_exact", Ty::Bool),
            opt("place_id", Ty::NullableText),
            opt("starts", Ty::NullableText),
            opt(
                "timing",
                Ty::NullableOneOf(&["zoned", "floating", "all-day"]),
            ),
            opt("title", Ty::NullableText),
            opt("url", Ty::NullableText),
            opt("zone", Ty::NullableText),
        ],
    )
    .pair("event.edit_occurrence")
    .say("reschedule", &["event"]),
    act(
        InApp,
        "event",
        "split",
        "event.split",
        &[
            opt("attachments", Ty::List),
            opt("availability", Ty::OneOf(&lookups::EVENT_AVAILABILITY)),
            opt("busy", Ty::Bool),
            opt("conference_url", Ty::NullableText),
            opt("description", Ty::NullableText),
            opt("ends", Ty::NullableText),
            opt("expected_rev", Ty::Int),
            opt("guests", Ty::List),
            req("id", Ty::Text),
            opt("lat", Ty::Num),
            opt("location", Ty::NullableText),
            opt("lon", Ty::Num),
            req("original_start", Ty::Text),
            opt("place_id", Ty::NullableText),
            opt("reminders", Ty::List),
            opt("rule", Ty::NullableText),
            opt("starts", Ty::Text),
            opt("status", Ty::OneOf(&lookups::EventStatus::CODES)),
            opt("timing", Ty::OneOf(&["zoned", "floating", "all-day"])),
            opt("title", Ty::Text),
            opt("travel_min", Ty::Int),
            opt("url", Ty::NullableText),
            opt("zone", Ty::NullableText),
        ],
    )
    .say_q("reschedule", &["event"], "split"),
    act(
        Write,
        "event",
        "cancel",
        "event.cancel",
        &[
            opt("expected_rev", Ty::Int).chat(Precondition),
            req("id", Ty::Text).typed(EntityRef).chat(Argument),
        ],
    )
    .say("cancel", &["event"]),
    act(
        Write,
        "event",
        "respond",
        "event.respond",
        &[
            opt("address", Ty::Text).typed(Email).chat(Argument),
            req("id", Ty::Text).typed(EntityRef).chat(Argument),
            opt("person_id", Ty::Text).typed(EntityRef).chat(Argument),
            req("status", Ty::OneOf(&lookups::GUEST_RESPONSE)).chat(Argument),
        ],
    )
    .say("respond", &["event"]),
    act(
        InApp,
        "event",
        "export_ics",
        "event.export_ics",
        &[
            opt("calendar_id", Ty::NullableText),
            opt("event_id", Ty::NullableText),
        ],
    )
    .irreversible()
    .owner()
    .hand(Handoff::OwnerCheck),
    act(
        InApp,
        "alert",
        "snooze",
        "alert.snooze",
        &[
            req("entity_id", Ty::Text),
            opt("reminder_id", Ty::Text),
            req("until", Ty::Text),
        ],
    )
    .say_q(
        "reschedule",
        &["task", "event", "document", "person", "locker_item"],
        "snooze",
    ),
    act(
        InApp,
        "reminder",
        "add",
        "reminder.add",
        &[
            screen("cadence", Ty::Bool),
            opt("date_id", Ty::Text),
            req("entity_id", Ty::Text),
            opt("field_id", Ty::Text),
            req("offset_min", Ty::Int),
        ],
    )
    .pair("reminder.remove")
    .say_q(
        "edit",
        &["task", "event", "document", "person", "locker_item"],
        "reminder",
    ),
    act(
        InApp,
        "reminder",
        "remove",
        "reminder.remove",
        &[req("id", Ty::Text)],
    )
    .pair("reminder.add")
    .say_q(
        "edit",
        &["task", "event", "document", "person", "locker_item"],
        "no_reminder",
    ),
    act(
        Write,
        "task",
        "add",
        "task.add",
        &[
            opt("anchor", Ty::OneOf(&lookups::RecurrenceAnchor::CODES)).chat(AppOnly),
            screen("capture", Ty::Object),
            opt("description", Ty::NullableText).chat(Argument),
            opt("done_at", Ty::NullableText).chat(AppOnly),
            opt("due", Ty::NullableText).typed(Date).chat(Argument),
            mint("id"),
            opt("location_lat", Ty::Num).chat(AppOnly),
            opt("location_lon", Ty::Num).chat(AppOnly),
            opt("location_name", Ty::NullableText).chat(Argument),
            opt("location_proximity", Ty::NullableOneOf(&["enter", "leave"])).chat(AppOnly),
            opt("location_radius_m", Ty::Num).chat(AppOnly),
            opt("parent_id", Ty::NullableText)
                .typed(EntityRef)
                .chat(Argument),
            opt("position", Ty::Num).chat(AppOnly),
            opt("priority", Ty::Int).chat(Argument),
            opt("reminders", Ty::List).chat(AppOnly),
            opt("rule", Ty::NullableText).chat(Argument),
            opt("scheduled_on", Ty::NullableText).chat(AppOnly),
            opt("section_id", Ty::NullableText)
                .typed(EntityRef)
                .chat(Argument),
            req("title", Ty::Text).chat(Argument),
            opt("url", Ty::NullableText).chat(Argument),
            opt("zone", Ty::NullableText).chat(AppOnly),
        ],
    )
    .arguments(ArgumentRule::Standalone("due"))
    .here(&[Scope::Home, Scope::Day, Scope::Person])
    .with(&["edge.add"])
    .pair("entity.trash")
    .say("create", &["task"]),
    act(
        Write,
        "task",
        "edit",
        "task.edit",
        &[
            opt("anchor", Ty::OneOf(&lookups::RecurrenceAnchor::CODES)).chat(AppOnly),
            opt("description", Ty::NullableText).chat(Argument),
            opt("due", Ty::NullableText)
                .typed(Date)
                .interval()
                .chat(Argument),
            opt("expected_rev", Ty::Int).chat(Precondition),
            screen("expected_starred_at", Ty::Text),
            req("id", Ty::Text).typed(EntityRef).chat(Argument),
            opt("location_lat", Ty::Num).chat(AppOnly),
            opt("location_lon", Ty::Num).chat(AppOnly),
            opt("location_name", Ty::NullableText).chat(Argument),
            opt("location_proximity", Ty::NullableOneOf(&["enter", "leave"])).chat(AppOnly),
            opt("location_radius_m", Ty::Num).chat(AppOnly),
            screen("parent_id", Ty::NullableText),
            opt("priority", Ty::Int).chat(Argument),
            opt("reminders", Ty::List).chat(AppOnly),
            opt("rule", Ty::NullableText).chat(Argument),
            opt("scheduled_on", Ty::NullableText).chat(AppOnly),
            opt("section_id", Ty::NullableText)
                .typed(EntityRef)
                .chat(Argument),
            screen("starred", Ty::Bool),
            opt("title", Ty::Text).chat(Argument),
            opt("url", Ty::NullableText).chat(Argument),
            opt("zone", Ty::NullableText).chat(AppOnly),
        ],
    )
    .say("edit", &["task"]),
    act(
        InApp,
        "task",
        "edit",
        "task.edit",
        &[
            opt("anchor", Ty::OneOf(&lookups::RecurrenceAnchor::CODES)),
            opt("description", Ty::NullableText),
            opt("due", Ty::NullableText),
            opt("expected_rev", Ty::Int),
            screen("expected_starred_at", Ty::Text),
            req("id", Ty::Text),
            opt("location_lat", Ty::Num),
            opt("location_lon", Ty::Num),
            opt("location_name", Ty::NullableText),
            opt("location_proximity", Ty::NullableOneOf(&["enter", "leave"])),
            opt("location_radius_m", Ty::Num),
            screen("parent_id", Ty::NullableText),
            opt("priority", Ty::Int),
            opt("reminders", Ty::List),
            opt("rule", Ty::NullableText),
            opt("scheduled_on", Ty::NullableText),
            opt("section_id", Ty::NullableText),
            screen("starred", Ty::Bool),
            opt("title", Ty::Text),
            opt("url", Ty::NullableText),
            opt("zone", Ty::NullableText),
        ],
    )
    .q("reschedule")
    .say("reschedule", &["task"]),
    act(
        Write,
        "task",
        "complete",
        "task.complete",
        &[req("id", Ty::Text).typed(EntityRef).chat(Argument)],
    )
    .pair("task.reopen")
    .say("complete", &["task"]),
    act(
        Write,
        "task",
        "reopen",
        "task.reopen",
        &[
            req("id", Ty::Text).typed(EntityRef).chat(Argument),
            opt("next_due", Ty::Text).chat(AppOnly),
            opt("next_id", Ty::Text).chat(AppOnly),
        ],
    )
    .pair("task.complete")
    .say("reopen", &["task"]),
    act(
        Write,
        "task",
        "cancel",
        "task.cancel",
        &[req("id", Ty::Text).typed(EntityRef).chat(Argument)],
    )
    .say("cancel", &["task"]),
    act(
        InApp,
        "task",
        "organize",
        "task.organize",
        &[
            opt("anchor", Ty::OneOf(&lookups::RecurrenceAnchor::CODES)),
            opt("expected_rev", Ty::Int),
            req("id", Ty::Text),
            opt("position", Ty::Num),
            opt("zone", Ty::NullableText),
        ],
    )
    .say("add_to", &["task"]),
    act(
        InApp,
        "task_list",
        "section_add",
        "task_list.section_add",
        &[
            req("id", Ty::Text),
            opt("position", Ty::Num),
            opt("section_id", Ty::Text),
            req("title", Ty::Text),
        ],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "task_list",
        "section_edit",
        "task_list.section_edit",
        &[
            req("id", Ty::Text),
            opt("position", Ty::Num),
            req("section_id", Ty::Text),
            opt("title", Ty::Text),
        ],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "task_list",
        "section_remove",
        "task_list.section_remove",
        &[req("id", Ty::Text), req("section_id", Ty::Text)],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "task_filter",
        "add",
        "task_filter.add",
        &[
            opt("due", Ty::OneOf(&lookups::FilterDue::CODES)),
            mint("id"),
            opt("inbox", Ty::Bool),
            opt("lists", Ty::List),
            opt("placed", Ty::Bool),
            opt("sort", Ty::OneOf(&lookups::FilterSort::CODES)),
            opt("starred", Ty::Bool),
            opt("tags", Ty::List),
            req("title", Ty::Text),
        ],
    )
    .pair("entity.trash")
    .hand(Handoff::Open),
    act(
        InApp,
        "task_filter",
        "edit",
        "task_filter.edit",
        &[
            opt("due", Ty::OneOf(&lookups::FilterDue::CODES)),
            req("id", Ty::Text),
            opt("inbox", Ty::Bool),
            opt("lists", Ty::List),
            opt("placed", Ty::Bool),
            opt("sort", Ty::OneOf(&lookups::FilterSort::CODES)),
            opt("starred", Ty::Bool),
            opt("tags", Ty::List),
            opt("title", Ty::Text),
        ],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "task",
        "export_ics",
        "task.export_ics",
        &[
            opt("list_id", Ty::NullableText),
            opt("task_id", Ty::NullableText),
        ],
    )
    .irreversible()
    .owner()
    .hand(Handoff::OwnerCheck),
    act(
        Write,
        "note",
        "add",
        "note.add",
        &[
            opt("body", Ty::Text).chat(Argument),
            opt("format", Ty::OneOf(&lookups::NOTE_FORMAT)).chat(AppOnly),
            mint("id"),
            opt("journal_on", Ty::NullableText)
                .typed(Date)
                .chat(Argument),
            opt("mood", Ty::NullableText).chat(Argument),
            opt("parent_id", Ty::NullableText)
                .typed(EntityRef)
                .chat(Argument),
            opt("properties", Ty::Object).chat(AppOnly),
            req("title", Ty::Text).chat(Argument),
        ],
    )
    .here(&[Scope::Home, Scope::Member, Scope::Person, Scope::Day])
    .with(&["edge.add"])
    .pair("entity.trash")
    .say("create", &["note"]),
    act(Write, "note", "append", "note.append", NOTE_ITEMS).say_q("edit", &["note"], "append"),
    act(Write, "note", "remove_item", "note.remove_item", NOTE_ITEMS).say_q(
        "edit",
        &["note"],
        "remove_item",
    ),
    act(Write, "note", "toggle_item", "note.toggle_item", NOTE_ITEMS).say_q(
        "edit",
        &["note"],
        "toggle_item",
    ),
    act(
        Write,
        "note",
        "edit",
        "note.edit",
        &[
            opt("body", Ty::Text).chat(AppOnly),
            opt("expected_rev", Ty::Int).chat(Precondition),
            opt("format", Ty::OneOf(&lookups::NOTE_FORMAT)).chat(AppOnly),
            req("id", Ty::Text).typed(EntityRef).chat(Argument),
            opt("journal_on", Ty::NullableText)
                .typed(Date)
                .chat(Argument),
            opt("mood", Ty::NullableText).chat(Argument),
            opt("properties", Ty::Object).chat(AppOnly),
            opt("title", Ty::Text).chat(Argument),
        ],
    )
    .say("edit", &["note"]),
    act(
        InApp,
        "note",
        "asset_add",
        "note.asset_add",
        &[
            req("blob", Ty::Text),
            opt("expected_rev", Ty::Int),
            req("id", Ty::Text),
            req("media_type", Ty::Text),
            req("name", Ty::Text),
        ],
    )
    .pair("note.asset_remove")
    .hand(Handoff::Open),
    act(
        InApp,
        "note",
        "asset_remove",
        "note.asset_remove",
        &[req("asset_id", Ty::Text), req("id", Ty::Text)],
    )
    .pair("note.asset_add")
    .hand(Handoff::Open),
    act(
        InApp,
        "note",
        "asset_reorder",
        "note.asset_reorder",
        &[req("id", Ty::Text), req("order", Ty::List)],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "note",
        "import",
        "note.import",
        &[
            opt("arrived_label", Ty::Text),
            opt("arrived_via", Ty::OneOf(&lookups::ARRIVAL_VIA)),
            opt("dry_run", Ty::Bool),
            req("files", Ty::List),
        ],
    )
    .pair("entity.trash")
    .hand(Handoff::PickFile),
    act(
        InApp,
        "note",
        "export",
        "note.export",
        &[opt("notebook_id", Ty::NullableText)],
    )
    .irreversible()
    .owner()
    .hand(Handoff::OwnerCheck),
    act(
        InApp,
        "note",
        "restore_version",
        "note.restore_version",
        &[req("id", Ty::Text), req("seq", Ty::Int)],
    )
    .say_q("restore", &["note"], "version"),
    act(
        Write,
        "document",
        "add",
        "document.add",
        &[
            opt("body_text", Ty::Text).chat(Argument),
            opt("parent_id", Ty::NullableText)
                .typed(EntityRef)
                .chat(Argument),
            mint("id"),
            opt("media_type", Ty::OneOf(&["text/plain", "text/markdown"])).chat(Argument),
            req("title", Ty::Text).chat(Argument),
        ],
    )
    .here(&[Scope::Home, Scope::Member, Scope::Person])
    .with(&["edge.add"])
    .pair("entity.trash")
    .say("create", &["document"]),
    act(
        InApp,
        "document",
        "add",
        "document.add",
        &[
            opt("arrived_label", Ty::Text),
            opt("arrived_via", Ty::OneOf(&lookups::ARRIVAL_VIA)),
            opt("attach_to", Ty::NullableText),
            req("blob", Ty::Text),
            opt("expires_on", Ty::NullableText),
            opt("file_created_at", Ty::NullableText),
            opt("parent_id", Ty::NullableText),
            mint("id"),
            req("media_type", Ty::Text),
            opt("original_name", Ty::NullableText),
            opt("size", Ty::Int),
            opt("extracted_text", Ty::Text),
            req("title", Ty::Text),
        ],
    )
    .q("file")
    .here(&[Scope::Home, Scope::Member, Scope::Person])
    .with(&["edge.add"])
    .pair("entity.trash")
    .hand(Handoff::PickFile),
    act(
        Write,
        "document",
        "edit",
        "document.edit",
        &[
            opt("body_text", Ty::Text).chat(Argument),
            opt("expected_rev", Ty::Int).chat(Precondition),
            opt("expires_on", Ty::NullableText)
                .typed(Date)
                .chat(Argument),
            req("id", Ty::Text).typed(EntityRef).chat(Argument),
            opt("title", Ty::Text).chat(Argument),
        ],
    )
    .say("edit", &["document"]),
    act(
        InApp,
        "document",
        "edit_pdf",
        "document.edit_pdf",
        &[
            req("changes", Ty::List),
            req("expected_rev", Ty::Int),
            req("id", Ty::Text),
        ],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "document",
        "add",
        "document.add",
        &[
            opt("parent_id", Ty::NullableText),
            mint_req("id"),
            req("sources", Ty::List),
            req("title", Ty::Text),
        ],
    )
    .q("pdf")
    .pair("entity.trash")
    .hand(Handoff::Open),
    act(
        InApp,
        "document",
        "set_signature",
        "document.set_signature",
        &[
            req("expected_rev", Ty::Int),
            req("sealed", Ty::NullableText),
        ],
    )
    .pair("document.set_signature")
    .hand(Handoff::Open),
    act(
        InApp,
        "document",
        "replace",
        "document.replace",
        &[
            req("blob", Ty::Text),
            opt("expires_on", Ty::NullableText),
            req("id", Ty::Text),
            opt("media_type", Ty::Text),
            opt("size", Ty::Int),
            opt("extracted_text", Ty::Text),
            opt("title", Ty::Text),
        ],
    )
    .hand(Handoff::PickFile),
    act(
        InApp,
        "document",
        "restore_version",
        "document.restore_version",
        &[req("id", Ty::Text), req("seq", Ty::Int)],
    )
    .say_q("restore", &["document"], "version"),
    act(
        InApp,
        "document",
        "export_zip",
        "document.export_zip",
        &[opt("folder_id", Ty::NullableText)],
    )
    .irreversible()
    .owner()
    .hand(Handoff::OwnerCheck),
    act(
        InApp,
        "photo",
        "add",
        "photo.add",
        &[
            opt("arrived_label", Ty::Text),
            opt("arrived_via", Ty::OneOf(&lookups::ARRIVAL_VIA)),
            opt("attach_to", Ty::NullableText),
            req("blob", Ty::Text),
            opt("burst", Ty::NullableText),
            opt("companion_blob", Ty::NullableText),
            opt("companion_media_type", Ty::NullableText),
            opt("companion_size", Ty::Int),
            opt("duration_s", Ty::Num),
            opt("edit_params", Ty::Object),
            opt("edited_from", Ty::NullableText),
            opt("exif", Ty::Object),
            opt("form", Ty::Text),
            opt("height", Ty::Int),
            opt("parent_id", Ty::NullableText),
            mint("id"),
            opt("lat", Ty::Num),
            opt("lon", Ty::Num),
            req("media_type", Ty::Text),
            opt("motion_blob", Ty::NullableText),
            opt("motion_duration_s", Ty::Num),
            opt("motion_size", Ty::Int),
            opt("offset_min", Ty::Int),
            opt("phash", Ty::NullableText),
            opt("place_id", Ty::NullableText),
            opt("size", Ty::Int),
            opt("taken_at", Ty::NullableText),
            opt("thumbhash", Ty::NullableText),
            opt("title", Ty::Text),
            opt("width", Ty::Int),
        ],
    )
    .here(&[Scope::Home, Scope::Member, Scope::Person])
    .with(&["edge.add"])
    .pair("entity.trash")
    .hand(Handoff::PickFile),
    act(
        Write,
        "photo",
        "edit",
        "photo.edit",
        &[
            opt("edit_params", Ty::Object).chat(AppOnly),
            opt("edited_from", Ty::NullableText).chat(Provenance),
            opt("expected_rev", Ty::Int).chat(Precondition),
            req("id", Ty::Text).typed(EntityRef).chat(Argument),
            opt("lat", Ty::Num).chat(AppOnly),
            opt("lon", Ty::Num).chat(AppOnly),
            opt("offset_min", Ty::Int).chat(Provenance),
            opt("place_id", Ty::NullableText)
                .typed(EntityRef)
                .chat(Argument),
            opt("taken_at", Ty::NullableText)
                .typed(DateTime)
                .chat(Argument),
        ],
    )
    .say("edit", &["photo"]),
    act(
        InApp,
        "photo",
        "export_zip",
        "photo.export_zip",
        &[opt("album_id", Ty::NullableText)],
    )
    .irreversible()
    .owner()
    .hand(Handoff::OwnerCheck),
    act(
        Write,
        "place",
        "add",
        "place.add",
        &[
            opt("address", Ty::NullableText).chat(Argument),
            mint("id"),
            opt("lat", Ty::Num).chat(AppOnly),
            opt("lon", Ty::Num).chat(AppOnly),
            req("title", Ty::Text).chat(Argument),
            opt("zone", Ty::NullableText).chat(AppOnly),
        ],
    )
    .pair("entity.trash")
    .hand(Handoff::Open),
    act(
        Write,
        "place",
        "edit",
        "place.edit",
        &[
            opt("address", Ty::NullableText).chat(Argument),
            req("id", Ty::Text).typed(EntityRef).chat(Argument),
            opt("lat", Ty::Num).chat(AppOnly),
            opt("lon", Ty::Num).chat(AppOnly),
            opt("title", Ty::Text).chat(Argument),
            opt("zone", Ty::NullableText).chat(AppOnly),
        ],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "place",
        "locate",
        "place.locate",
        &[req("id", Ty::Text), opt("locality", Ty::NullableText)],
    )
    .hand(Handoff::Open),
    act(
        Write,
        "place",
        "merge",
        "place.merge",
        &[
            req("from", Ty::Text).typed(EntityRef).chat(Argument),
            req("into", Ty::Text).typed(EntityRef).chat(Argument),
        ],
    )
    .irreversible()
    .outlined()
    .hand(Handoff::Destructive),
    act(
        Write,
        "person",
        "add",
        "person.add",
        &[
            opt("cadence_days", Ty::Int).unit("days").chat(Argument),
            opt("department", Ty::Text).chat(Argument),
            opt("family", Ty::Text).chat(Argument),
            opt("form", Ty::Text).chat(AppOnly),
            opt("given", Ty::Text).chat(Argument),
            mint("id"),
            opt("list_id", Ty::Text).chat(AppOnly),
            opt("met", Ty::Text).chat(Argument),
            opt("middle", Ty::Text).chat(AppOnly),
            opt("nickname", Ty::Text).chat(Argument),
            opt("notes", Ty::Text).chat(Argument),
            opt("org", Ty::Text).chat(Argument),
            opt("phonetic", Ty::Text).chat(AppOnly),
            opt("prefix", Ty::Text).chat(AppOnly),
            opt("role", Ty::Text).chat(Argument),
            opt("suffix", Ty::Text).chat(AppOnly),
            req("title", Ty::Text).chat(Argument),
        ],
    )
    .here(&[Scope::Home])
    .pair("entity.trash")
    .say("create", &["person"]),
    act(
        InApp,
        "person",
        "save",
        "person.save",
        &[
            req("contacts", Ty::List),
            req("create", Ty::Bool),
            req("dates", Ty::List),
            opt("cadence_days", Ty::Int),
            opt("department", Ty::NullableText),
            opt("expected_rev", Ty::Int),
            opt("family", Ty::NullableText),
            opt("form", Ty::NullableText),
            opt("given", Ty::NullableText),
            mint("id"),
            opt("met", Ty::NullableText),
            opt("middle", Ty::NullableText),
            opt("nickname", Ty::NullableText),
            opt("notes", Ty::NullableText),
            opt("org", Ty::NullableText),
            opt("phonetic", Ty::NullableText),
            opt("prefix", Ty::NullableText),
            opt("role", Ty::NullableText),
            opt("suffix", Ty::NullableText),
            req("title", Ty::Text),
        ],
    )
    .pair("entity.trash")
    .hand(Handoff::Open),
    act(
        Write,
        "person",
        "edit",
        "person.edit",
        &[
            opt("cadence_days", Ty::Int).unit("days").chat(Argument),
            opt("department", Ty::NullableText).chat(Argument),
            opt("expected_rev", Ty::Int).chat(Precondition),
            opt("family", Ty::NullableText).chat(Argument),
            opt("form", Ty::Text).chat(AppOnly),
            opt("given", Ty::NullableText).chat(Argument),
            req("id", Ty::Text).typed(EntityRef).chat(Argument),
            opt("met", Ty::NullableText).chat(Argument),
            opt("middle", Ty::NullableText).chat(AppOnly),
            opt("nickname", Ty::NullableText).chat(Argument),
            opt("notes", Ty::NullableText).chat(Argument),
            opt("org", Ty::NullableText).chat(Argument),
            opt("phonetic", Ty::NullableText).chat(AppOnly),
            opt("prefix", Ty::NullableText).chat(AppOnly),
            opt("role", Ty::NullableText).chat(Argument),
            opt("sort_name", Ty::NullableText).chat(AppOnly),
            opt("suffix", Ty::NullableText).chat(AppOnly),
            opt("title", Ty::Text).chat(Argument),
        ],
    )
    .say("edit", &["person"]),
    act(
        InApp,
        "person",
        "edit",
        "person.edit",
        &[
            opt("cadence_days", Ty::Int),
            opt("department", Ty::NullableText),
            opt("expected_rev", Ty::Int),
            opt("family", Ty::NullableText),
            opt("form", Ty::Text),
            opt("given", Ty::NullableText),
            req("id", Ty::Text),
            opt("met", Ty::NullableText),
            opt("middle", Ty::NullableText),
            opt("nickname", Ty::NullableText),
            opt("notes", Ty::NullableText),
            opt("org", Ty::NullableText),
            opt("phonetic", Ty::NullableText),
            opt("prefix", Ty::NullableText),
            opt("role", Ty::NullableText),
            opt("sort_name", Ty::NullableText),
            opt("suffix", Ty::NullableText),
            opt("title", Ty::Text),
        ],
    )
    .q("cadence")
    .say_q("edit", &["person"], "cadence"),
    act(
        Write,
        "person",
        "add_date",
        "person.add_date",
        &[
            req("date", Ty::Text).typed(Date).chat(Argument),
            req("id", Ty::Text).typed(EntityRef).chat(Argument),
            opt("kind", Ty::Text)
                .typed(Enum(&lookups::PersonDateKind::CODES))
                .chat(Argument),
            opt("label", Ty::Text).chat(Argument),
            opt("reminders", Ty::List).chat(AppOnly),
        ],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "person",
        "edit_date",
        "person.edit_date",
        &[
            opt("date", Ty::Text),
            req("date_id", Ty::Text),
            opt("kind", Ty::Text),
            opt("label", Ty::NullableText),
        ],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "person",
        "remove_date",
        "person.remove_date",
        &[req("date_id", Ty::Text)],
    )
    .hand(Handoff::Open),
    act(
        Write,
        "person",
        "add_note",
        "person.add_note",
        &[
            req("id", Ty::Text).typed(EntityRef).chat(Argument),
            opt("note_id", Ty::Text).chat(AppOnly),
            opt("title", Ty::Text).chat(Ask),
            opt("body", Ty::Text).chat(Argument),
        ],
    )
    .here(&[Scope::Person])
    .pair("entity.trash")
    .say_q("create", &["note"], "person"),
    act(
        Write,
        "person",
        "add_relationship",
        "person.add_relationship",
        &[
            req("id", Ty::Text).typed(EntityRef).chat(Argument),
            req("kind", Ty::Text).chat(Argument),
            req("name", Ty::Text).chat(Argument),
            opt("pet", Ty::Text).chat(Argument),
            opt("related_id", Ty::Text).typed(EntityRef).chat(Argument),
        ],
    )
    .pair("person.set_relationship")
    .hand(Handoff::Open),
    act(
        InApp,
        "person",
        "set_relationship",
        "person.set_relationship",
        &[
            req("back", Ty::NullableText),
            req("id", Ty::Text),
            req("kind", Ty::NullableText),
            req("related_id", Ty::Text),
        ],
    )
    .pair("person.set_relationship")
    .hand(Handoff::Open),
    act(
        InApp,
        "person",
        "set_birthday_alerts",
        "person.set_birthday_alerts",
        &[
            req("before_days", Ty::Int),
            req("minute", Ty::Int),
            req("on", Ty::Bool),
            req("people", Ty::List),
        ],
    )
    .pair("person.set_birthday_alerts")
    .hand(Handoff::Open),
    act(
        Write,
        "person",
        "save_contact_point",
        "person.save_contact_point",
        &[
            req("id", Ty::Text).typed(EntityRef).chat(Argument),
            req("kind", Ty::Text)
                .typed(Enum(&[
                    "phone", "email", "address", "url", "handle", "social", "im",
                ]))
                .chat(Argument),
            opt("label", Ty::NullableText).chat(Argument),
            opt("point_id", Ty::Text).chat(AppOnly),
            opt("preferred", Ty::Bool).chat(Argument),
            req("value", Ty::Text).typed(ContactValue).chat(Argument),
        ],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "person",
        "remove_contact_point",
        "person.remove_contact_point",
        &[req("point_id", Ty::Text)],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "person",
        "prefer_contact_point",
        "person.prefer_contact_point",
        &[req("point_id", Ty::Text), opt("preferred", Ty::Bool)],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "person",
        "add_org",
        "person.add_org",
        &[
            opt("department", Ty::NullableText),
            req("id", Ty::Text),
            req("org", Ty::Text),
            opt("org_id", Ty::Text),
            opt("position", Ty::Num),
            opt("role", Ty::NullableText),
        ],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "person",
        "edit_org",
        "person.edit_org",
        &[
            opt("department", Ty::NullableText),
            opt("expected_rev", Ty::Int),
            req("id", Ty::Text),
            opt("org", Ty::Text),
            req("org_id", Ty::Text),
            opt("position", Ty::Num),
            opt("role", Ty::NullableText),
        ],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "person",
        "remove_org",
        "person.remove_org",
        &[
            opt("expected_rev", Ty::Int),
            req("id", Ty::Text),
            req("org_id", Ty::Text),
        ],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "person",
        "reorder_contact_points",
        "person.reorder_contact_points",
        &[req("id", Ty::Text), req("order", Ty::List)],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "person",
        "set_avatar",
        "person.set_avatar",
        &[opt("blob", Ty::NullableText), req("id", Ty::Text)],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "person",
        "move",
        "person.move",
        &[req("id", Ty::Text), opt("list_id", Ty::NullableText)],
    )
    .say("add_to", &["person"]),
    act(
        Write,
        "person",
        "merge",
        "person.merge",
        &[
            req("from", Ty::Text).typed(EntityRef).chat(Argument),
            req("into", Ty::Text).typed(EntityRef).chat(Argument),
        ],
    )
    .irreversible()
    .outlined()
    .hand(Handoff::Destructive),
    act(
        InApp,
        "person",
        "import_vcf",
        "person.import_vcf",
        &[
            opt("arrived_label", Ty::Text),
            opt("arrived_via", Ty::OneOf(&lookups::ARRIVAL_VIA)),
            req("cards", Ty::Text),
            opt("dry_run", Ty::Bool),
            opt("merge", Ty::Bool),
        ],
    )
    .pair("entity.trash")
    .hand(Handoff::PickFile),
    act(
        InApp,
        "person",
        "import_csv",
        "person.import_csv",
        &[
            opt("arrived_label", Ty::Text),
            opt("arrived_via", Ty::OneOf(&lookups::ARRIVAL_VIA)),
            req("csv", Ty::Text),
            opt("dry_run", Ty::Bool),
            opt("merge", Ty::Bool),
        ],
    )
    .pair("entity.trash")
    .hand(Handoff::PickFile),
    act(
        InApp,
        "person",
        "export_vcf",
        "person.export_vcf",
        &[
            opt("list_id", Ty::NullableText),
            opt("person_id", Ty::NullableText),
            opt("to_share", Ty::Bool),
        ],
    )
    .irreversible()
    .owner()
    .hand(Handoff::OwnerCheck),
    act(
        InApp,
        "person",
        "export_csv",
        "person.export_csv",
        &[
            opt("list_id", Ty::NullableText),
            opt("person_id", Ty::NullableText),
            opt("to_share", Ty::Bool),
        ],
    )
    .irreversible()
    .owner()
    .hand(Handoff::OwnerCheck),
    act(
        Write,
        "touch",
        "add",
        "touch.add",
        &[
            opt("ends", Ty::Text).typed(DateTime).chat(Argument),
            mint("id"),
            req("kind", Ty::Text).chat(Argument),
            opt("notes", Ty::Text).chat(Argument),
            opt("offset_min", Ty::Int).chat(Provenance),
            req("people", Ty::List).typed(RefList(100)).chat(Argument),
            opt("place_id", Ty::Text).typed(EntityRef).chat(Argument),
            opt("starts", Ty::Text).typed(DateTime).chat(Argument),
        ],
    )
    .here(&[Scope::Person, Scope::Day])
    .with(&["edge.add"])
    .pair("entity.trash")
    .say("log", &["person"]),
    act(
        Write,
        "touch",
        "edit",
        "touch.edit",
        &[
            opt("append", Ty::Bool).chat(AppOnly),
            opt("ends", Ty::NullableText).typed(DateTime).chat(Argument),
            opt("expected_rev", Ty::Int).chat(Precondition),
            req("id", Ty::Text).typed(EntityRef).chat(Argument),
            opt("kind", Ty::Text).chat(Argument),
            opt("notes", Ty::NullableText).chat(Argument),
            opt("offset_min", Ty::Int).chat(Provenance),
            opt("people", Ty::List).typed(RefList(100)).chat(Argument),
            opt("place_id", Ty::NullableText)
                .typed(EntityRef)
                .chat(Argument),
            opt("starts", Ty::Text).typed(DateTime).chat(Argument),
        ],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "medicine",
        "add",
        "medicine.add",
        &[
            mint_req("id"),
            req("title", Ty::Text),
            opt("low_at", Ty::Int),
            opt("alert", Ty::Bool),
            opt("zone", Ty::Text),
            req("plan", Ty::Object),
        ],
    )
    .pair("entity.trash")
    .hand(Handoff::Open),
    act(
        InApp,
        "medicine",
        "edit",
        "medicine.edit",
        &[
            req("id", Ty::Text),
            req("expected_rev", Ty::Int),
            opt("zone", Ty::Text),
            opt("plan", Ty::Object),
            opt("title", Ty::Text),
            opt("alert", Ty::Bool),
            opt("supply", Ty::Int),
            opt("low_at", Ty::Int),
        ],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "medicine",
        "record",
        "medicine.record",
        &[
            req("id", Ty::Text),
            opt("expected_rev", Ty::Int),
            req("dose", Ty::Object),
        ],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "cycle_day",
        "add",
        "cycle_day.add",
        &[
            mint_req("id"),
            req("day", Ty::Text),
            req("bleeding", Ty::OneOf(&["none", "light", "medium", "heavy"])),
            opt("feelings", Ty::List),
            opt("note", Ty::NullableText),
        ],
    )
    .pair("entity.trash")
    .hand(Handoff::Open),
    act(
        InApp,
        "cycle_day",
        "edit",
        "cycle_day.edit",
        &[
            req("id", Ty::Text),
            req("expected_rev", Ty::Int),
            req("day", Ty::Text),
            req("bleeding", Ty::OneOf(&["none", "light", "medium", "heavy"])),
            opt("feelings", Ty::List),
            opt("note", Ty::NullableText),
        ],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "food_entry",
        "add",
        "food_entry.add",
        &[
            mint_req("id"),
            req("day", Ty::Text),
            req(
                "meal",
                Ty::OneOf(&["breakfast", "lunch", "dinner", "snacks"]),
            ),
            req("title", Ty::Text),
            opt("amount", Ty::NullableText),
            opt("kcal", Ty::Num),
            opt("protein_g", Ty::Num),
            opt("carbs_g", Ty::Num),
            opt("fat_g", Ty::Num),
        ],
    )
    .pair("entity.trash")
    .hand(Handoff::Open),
    act(
        InApp,
        "food_entry",
        "edit",
        "food_entry.edit",
        &[
            req("id", Ty::Text),
            req("expected_rev", Ty::Int),
            req("day", Ty::Text),
            req(
                "meal",
                Ty::OneOf(&["breakfast", "lunch", "dinner", "snacks"]),
            ),
            req("title", Ty::Text),
            opt("amount", Ty::NullableText),
            opt("kcal", Ty::Num),
            opt("protein_g", Ty::Num),
            opt("carbs_g", Ty::Num),
            opt("fat_g", Ty::Num),
        ],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "water",
        "add",
        "water.add",
        &[
            mint_req("id"),
            req("at", Ty::Text),
            req("offset_min", Ty::Int),
            req("size", Ty::OneOf(&["glass", "bottle", "other"])),
            opt("ml", Ty::Int),
        ],
    )
    .pair("entity.trash")
    .with(&["measurement.add"])
    .hand(Handoff::Open),
    act(
        InApp,
        "water",
        "remove",
        "water.remove",
        &[req("id", Ty::Text), req("expected_rev", Ty::Int)],
    )
    .pair("water.restore")
    .with(&["entity.trash"])
    .hand(Handoff::Open),
    act(
        InApp,
        "water",
        "restore",
        "water.restore",
        &[req("id", Ty::Text), req("expected_rev", Ty::Int)],
    )
    .pair("water.remove")
    .with(&["entity.restore"])
    .hand(Handoff::Open),
    act(
        InApp,
        "health",
        "import",
        "health.import",
        &[
            req(
                "kind",
                Ty::OneOf(&["gym", "medicine", "cycle", "food", "water"]),
            ),
            req("input", Ty::Object),
        ],
    )
    .pair("entity.trash")
    .hand(Handoff::PickFile),
    act(
        Write,
        "workout",
        "add",
        "workout.add",
        &[
            opt("climb_m", Ty::Num).unit("m").chat(Argument),
            opt("distance_m", Ty::Num).unit("m").chat(Argument),
            opt("ends", Ty::Text).typed(DateTime).chat(Argument),
            opt("energy_kcal", Ty::Num).unit("kcal").chat(Argument),
            screen("exercises", Ty::List),
            opt("heart_bpm", Ty::Int).unit("bpm").chat(Argument),
            mint("id"),
            opt("moving_s", Ty::Int).unit("s").chat(Argument),
            opt("notes", Ty::Text).chat(Argument),
            opt("offset_min", Ty::Int).chat(Provenance),
            opt("place_id", Ty::Text).typed(EntityRef).chat(Argument),
            opt("recorded_by", Ty::Text).chat(Provenance),
            req("starts", Ty::Text).typed(DateTime).chat(Argument),
            opt("title", Ty::Text).chat(Argument),
            opt("kind", Ty::Text).chat(Argument),
            opt("people", Ty::List).typed(RefList(50)).chat(Argument),
        ],
    )
    .here(&[Scope::Person, Scope::Day])
    .with(&["edge.add"])
    .pair("entity.trash")
    .say("create", &["workout"]),
    act(
        Write,
        "workout",
        "edit",
        "workout.edit",
        &[
            opt("climb_m", Ty::Num).unit("m").chat(Argument),
            opt("distance_m", Ty::Num).unit("m").chat(Argument),
            opt("ends", Ty::NullableText).typed(DateTime).chat(Argument),
            opt("energy_kcal", Ty::Num).unit("kcal").chat(Argument),
            opt("expected_rev", Ty::Int).chat(Precondition),
            screen("exercises", Ty::List),
            opt("heart_bpm", Ty::Int).unit("bpm").chat(Argument),
            req("id", Ty::Text).typed(EntityRef).chat(Argument),
            opt("moving_s", Ty::Int).unit("s").chat(Argument),
            opt("notes", Ty::NullableText).chat(Argument),
            opt("offset_min", Ty::Int).chat(Provenance),
            opt("place_id", Ty::NullableText)
                .typed(EntityRef)
                .chat(Argument),
            opt("recorded_by", Ty::NullableText).chat(Provenance),
            opt("starts", Ty::Text).typed(DateTime).chat(Argument),
            opt("title", Ty::Text).chat(Argument),
            opt("kind", Ty::Text).chat(Argument),
            opt("people", Ty::List).typed(RefList(50)).chat(Argument),
        ],
    )
    .say("edit", &["workout"]),
    act(
        InApp,
        "workout_kind",
        "add",
        "workout_kind.add",
        &[req("title", Ty::Text)],
    )
    .pair("entity.purge")
    .hand(Handoff::Open),
    act(
        Write,
        "measurement",
        "add",
        "measurement.add",
        &[
            opt("at", Ty::Text).typed(DateTime).chat(Argument),
            opt("context", Ty::Text).chat(AppOnly),
            opt("day", Ty::Text).typed(Date).chat(Argument),
            mint("id"),
            req("metric", Ty::Text)
                .typed(Enum(&lookups::CHAT_HEALTH_METRICS))
                .chat(Argument),
            opt("offset_min", Ty::Int).chat(Provenance),
            opt("person_id", Ty::Text).chat(AppOnly),
            opt("sleep_on", Ty::NullableText).chat(AppOnly),
            req("value", Ty::Num).chat(Argument),
            opt("value2", Ty::Num).chat(AppOnly),
        ],
    )
    .here(&[Scope::Day])
    .pair("measurement.clear")
    .say("create", &["measurement"]),
    act(
        InApp,
        "measurement",
        "edit",
        "measurement.edit",
        &[
            opt("at", Ty::Text),
            opt("context", Ty::NullableText),
            opt("expected_rev", Ty::Int),
            req("id", Ty::Text),
            opt("offset_min", Ty::Int),
            opt("sleep_on", Ty::NullableText),
            opt("value", Ty::Num),
            opt("value2", Ty::Num),
        ],
    )
    .hand(Handoff::Open),
    act(
        Write,
        "measurement",
        "clear",
        "measurement.clear",
        &[
            req("day", Ty::Text).typed(Date).chat(Defaulted),
            req("metric", Ty::Text)
                .typed(Enum(&lookups::DAILY_HEALTH_METRICS))
                .chat(Argument),
            opt("person_id", Ty::Text).chat(AppOnly),
        ],
    )
    .pair("measurement.add")
    .say("delete", &["measurement"]),
    act(
        InApp,
        "health",
        "export_csv",
        "health.export_csv",
        &[
            opt("id", Ty::NullableText),
            opt("metric", Ty::NullableText),
            req("what", Ty::OneOf(&["measurements", "readings", "workouts"])),
        ],
    )
    .irreversible()
    .owner()
    .hand(Handoff::OwnerCheck),
    act(
        InApp,
        "health",
        "import_apple_xml",
        "health.import_apple_xml",
        &[
            opt("label", Ty::Text),
            opt("path", Ty::Text),
            opt("person_id", Ty::Text),
            opt("xml", Ty::Text),
        ],
    )
    .pair("entity.trash")
    .hand(Handoff::PickFile),
    act(
        InApp,
        "locker",
        "add_item",
        "locker.add_item",
        &[
            opt("arrived_label", Ty::Text),
            opt("arrived_via", Ty::OneOf(&lookups::ARRIVAL_VIA)),
            opt("compromised", Ty::Bool),
            opt("fields", Ty::List),
            mint_req("id"),
            opt("password_history", Ty::List),
            opt("reprompt", Ty::Bool),
            req("title", Ty::Text),
            req("type", Ty::OneOf(&lookups::LockerType::CODES)),
        ],
    )
    .pair("entity.trash")
    .say("create", &["locker_item"]),
    act(
        InApp,
        "locker",
        "import",
        "locker.import",
        &[
            opt("arrived_label", Ty::Text),
            opt("arrived_via", Ty::OneOf(&lookups::ARRIVAL_VIA)),
            req("items", Ty::List),
        ],
    )
    .pair("entity.trash")
    .hand(Handoff::PickFile),
    act(
        InApp,
        "locker",
        "edit_item",
        "locker.edit_item",
        &[
            opt("compromised", Ty::Bool),
            opt("expected_rev", Ty::Int),
            opt("fields", Ty::List),
            req("id", Ty::Text),
            opt("remove", Ty::List),
            opt("reprompt", Ty::Bool),
            opt("title", Ty::Text),
            opt("type", Ty::OneOf(&lookups::LockerType::CODES)),
        ],
    )
    .owner()
    .say("edit", &["locker_item"]),
    act(
        InApp,
        "locker",
        "duplicate_item",
        "locker.duplicate_item",
        &[
            opt("fields", Ty::List),
            req("id", Ty::Text),
            mint_req("new_item_id"),
        ],
    )
    .pair("entity.trash")
    .hand(Handoff::Open),
    act(
        InApp,
        "locker",
        "set_field",
        "locker.set_field",
        &[
            opt("blob", Ty::Text),
            opt("changed", Ty::Bool),
            opt("field_id", Ty::Text),
            opt("field_key", Ty::Text),
            req("id", Ty::Text),
            opt("key_id", Ty::Text),
            opt(
                "kind",
                Ty::OneOf(&centraid_vault::commands::locker::FIELD_KINDS),
            ),
            opt("label", Ty::Text),
            opt(
                "match_mode",
                Ty::NullableOneOf(&centraid_vault::commands::locker::URL_MATCH_MODES),
            ),
            opt("position", Ty::Num),
            opt("section", Ty::Text),
            opt("value", Ty::Text),
        ],
    )
    .owner()
    .say_q("edit", &["locker_item"], "field"),
    act(
        InApp,
        "locker",
        "remove_field",
        "locker.remove_field",
        &[req("field_id", Ty::Text), req("id", Ty::Text)],
    )
    .say_q("delete", &["locker_item"], "field"),
    act(
        InApp,
        "locker",
        "set_passkey",
        "locker.set_passkey",
        &[
            opt("algorithm", Ty::Text),
            opt("credential_id", Ty::Text),
            opt("display_name", Ty::Text),
            req("id", Ty::Text),
            opt("key_id", Ty::Text),
            opt("passkey_id", Ty::Text),
            opt("private_key", Ty::Text),
            req("rp_id", Ty::Text),
            opt("rp_name", Ty::Text),
            opt("user_handle", Ty::Text),
            opt("user_name", Ty::Text),
        ],
    )
    .owner()
    .hand(Handoff::Open),
    act(
        InApp,
        "locker",
        "remove_passkey",
        "locker.remove_passkey",
        &[req("id", Ty::Text), req("passkey_id", Ty::Text)],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "locker",
        "totp_code",
        "locker.totp_code",
        &[opt("field_id", Ty::Text), req("id", Ty::Text)],
    )
    .irreversible()
    .owner()
    .card(Handoff::Reveal, "reveal", &["locker_item"]),
    act(
        InApp,
        "locker",
        "export",
        "locker.export",
        &[
            req("confirm", Ty::Bool),
            req("device_passcode", Ty::Bool),
            opt("include_trashed", Ty::Bool),
            opt("passphrase", Ty::Text),
        ],
    )
    .irreversible()
    .owner()
    .hand(Handoff::OwnerCheck),
    act(
        InApp,
        "follow",
        "stop",
        "follow.stop",
        &[req("ref", Ty::Text), req("system", Ty::Text)],
    )
    .irreversible()
    .outlined()
    .hand(Handoff::Open),
    act(
        InApp,
        "follow",
        "take_stated",
        "follow.take_stated",
        &[
            req("entity", Ty::Text),
            req("field", Ty::Text),
            opt("item_key", Ty::Text),
            opt("origin", Ty::Text),
        ],
    )
    .hand(Handoff::Open),
    act(
        InApp,
        "thread",
        "rename",
        "thread.rename",
        &[req("id", Ty::Text), req("title", Ty::Text)],
    )
    .hand(Handoff::Open),
];
