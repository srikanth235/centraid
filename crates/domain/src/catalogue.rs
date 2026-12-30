//! THE ACTION TABLE: every vault command a member or the assistant intends, as an action
//! (app-plane section 4). Each row's input is the vault command's own, typed; the registry test
//! holds each field to the command's schema and each row to the rules of the catalogue.

use centraid_vault::lookups;

use crate::action::{ActionDecl, Handoff, Scope, Ty, act, mint, mint_req, opt, req, screen};

const fn restore_repeat(qualifier: &'static str, inverse: &'static str) -> ActionDecl {
    const INPUT: &[crate::action::Field] = &[req("expected_rev", Ty::Int), req("id", Ty::Text)];
    act("txn", "restore_repeat", "txn.restore_repeat", INPUT)
        .q(qualifier)
        .pair(inverse)
        .hand(Handoff::Open)
}

pub const ACTIONS: &[ActionDecl] = &[
    act(
        "vault",
        "add_item",
        "vault.add_item",
        &[
            mint("id"),
            req("recipe", Ty::Object),
            req("title", Ty::Text),
        ],
    )
    .q("widget")
    .pair("entity.trash")
    .hand(Handoff::Open),
    act(
        "vault",
        "edit_item",
        "vault.edit_item",
        &[
            req("expected_rev", Ty::Int),
            req("id", Ty::Text),
            req("recipe", Ty::Object),
            req("title", Ty::Text),
        ],
    )
    .q("widget")
    .hand(Handoff::Open),
    act(
        "goal",
        "add",
        "goal.add",
        &[
            req("account_id", Ty::Text),
            opt("by_day", Ty::NullableText),
            req("currency", Ty::Text),
            mint_req("id"),
            opt("monthly_minor", Ty::Int),
            req("starting_minor", Ty::Int),
            req("target_minor", Ty::Int),
            req("title", Ty::Text),
        ],
    )
    .pair("entity.trash")
    .hand(Handoff::Open),
    act(
        "goal",
        "edit",
        "goal.edit",
        &[
            req("account_id", Ty::Text),
            opt("by_day", Ty::NullableText),
            req("currency", Ty::Text),
            opt("expected_rev", Ty::Int),
            req("id", Ty::Text),
            opt("monthly_minor", Ty::Int),
            req("starting_minor", Ty::Int),
            req("target_minor", Ty::Int),
            req("title", Ty::Text),
        ],
    )
    .hand(Handoff::Open),
    act(
        "goal",
        "record",
        "goal.record",
        &[
            req("amount_minor", Ty::Int),
            req("day", Ty::Text),
            req("entry_id", Ty::Text),
            opt("expected_rev", Ty::Int),
            req("id", Ty::Text),
        ],
    )
    .hand(Handoff::Open),
    act(
        "account",
        "add",
        "account.add",
        &[
            opt("currency", Ty::Text),
            opt("external_ref", Ty::Text),
            mint("id"),
            opt("on_budget", Ty::Bool),
            opt("opening_minor", Ty::Int),
            opt("opening_owed", Ty::Bool),
            opt("opening_on", Ty::NullableText),
            req("title", Ty::Text),
            req("type", Ty::Text),
        ],
    )
    .pair("entity.trash")
    .say("create", &["account"])
    .names(&[("title", &["name"]), ("type", &["type"])]),
    act(
        "account",
        "edit",
        "account.edit",
        &[
            opt("currency", Ty::Text),
            opt("expected_rev", Ty::Int),
            opt("external_ref", Ty::NullableText),
            req("id", Ty::Text),
            opt("on_budget", Ty::Bool),
            opt("title", Ty::Text),
            opt("type", Ty::Text),
        ],
    )
    .pair("account.edit")
    .say("edit", &["account"])
    .names(&[("title", &["name"])]),
    act(
        "account",
        "edit",
        "account.edit",
        &[
            opt("currency", Ty::Text),
            opt("expected_rev", Ty::Int),
            opt("external_ref", Ty::NullableText),
            req("id", Ty::Text),
            opt("on_budget", Ty::Bool),
            opt("title", Ty::Text),
            opt("type", Ty::Text),
        ],
    )
    .q("currency")
    .pair("account.edit/currency")
    .outlined()
    .hand(Handoff::Destructive),
    act(
        "account",
        "set_opening",
        "account.set_opening",
        &[
            opt("expected_rev", Ty::Int),
            req("id", Ty::Text),
            req("opening_minor", Ty::Int),
            opt("opening_owed", Ty::Bool),
            opt("opening_on", Ty::NullableText),
        ],
    )
    .say_q("edit", &["account"], "opening"),
    act(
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
        "txn",
        "pay_loan",
        "txn.pay_loan",
        &[
            req("expected_owed_minor", Ty::Int),
            req("expected_rev", Ty::Int),
            opt("extra_minor", Ty::Int),
            req("id", Ty::Text),
            req("posted_on", Ty::Text),
        ],
    )
    .pair("txn.undo_loan_payment/pay")
    .hand(Handoff::Open),
    act(
        "txn",
        "import_loan_payment",
        "txn.import_loan_payment",
        &[
            req("expected_rev", Ty::Int),
            req("id", Ty::Text),
            req("inflow_id", Ty::Text),
            req("interest_id", Ty::Text),
            req("month", Ty::Text),
            req("outflow_id", Ty::Text),
        ],
    )
    .pair("txn.undo_loan_payment/import")
    .hand(Handoff::Open),
    act(
        "txn",
        "undo_loan_payment",
        "txn.undo_loan_payment",
        &[
            req("expected_rev", Ty::Int),
            req("id", Ty::Text),
            req("month", Ty::Text),
            req("outflow_id", Ty::Text),
        ],
    )
    .q("pay")
    .pair("txn.pay_loan")
    .hand(Handoff::Open),
    act(
        "txn",
        "undo_loan_payment",
        "txn.undo_loan_payment",
        &[
            req("expected_rev", Ty::Int),
            req("id", Ty::Text),
            req("month", Ty::Text),
            req("outflow_id", Ty::Text),
        ],
    )
    .q("import")
    .pair("txn.import_loan_payment")
    .hand(Handoff::Open),
    act(
        "budget",
        "set",
        "budget.set",
        &[
            req("amount_minor", Ty::Int),
            opt("carry", Ty::Bool),
            req("category_id", Ty::Text),
            opt("currency", Ty::Text),
            req("month", Ty::Text),
        ],
    )
    .pair("budget.set")
    .say("edit", &["budget"]),
    act(
        "budget",
        "set_carry",
        "budget.set_carry",
        &[
            req("carry", Ty::Bool),
            req("category_id", Ty::Text),
            opt("currency", Ty::Text),
            req("month", Ty::Text),
        ],
    )
    .pair("budget.set_carry")
    .say_q("edit", &["budget"], "carry"),
    act(
        "category",
        "add",
        "category.add",
        &[
            mint("id"),
            opt("parent_id", Ty::Text),
            req("title", Ty::Text),
        ],
    )
    .pair("entity.purge")
    .say("create", &["category"])
    .names(&[("title", &["name"])]),
    act(
        "category",
        "delete",
        "category.delete",
        &[req("id", Ty::Text)],
    )
    .irreversible()
    .outlined()
    .hand(Handoff::Destructive),
    act(
        "checkpoint",
        "record",
        "checkpoint.record",
        &[
            req("account_id", Ty::Text),
            req("balance_minor", Ty::Int),
            req("day", Ty::Text),
        ],
    )
    .here(&[Scope::Account])
    .pair("checkpoint.record")
    .say("log", &["account"]),
    act(
        "txn",
        "add_repeat",
        "txn.add_repeat",
        &[
            req("account_id", Ty::Text),
            mint_req("id"),
            opt("source_id", Ty::NullableText),
            req("term", Ty::Object),
            opt("to_account_id", Ty::NullableText),
        ],
    )
    .pair("txn.restore_repeat/add")
    .hand(Handoff::Open),
    act(
        "txn",
        "edit_repeat",
        "txn.edit_repeat",
        &[
            req("expected_rev", Ty::Int),
            req("id", Ty::Text),
            req("term", Ty::Object),
        ],
    )
    .pair("txn.restore_repeat/edit")
    .hand(Handoff::Open),
    act(
        "txn",
        "stop_repeat",
        "txn.stop_repeat",
        &[req("expected_rev", Ty::Int), req("id", Ty::Text)],
    )
    .pair("txn.restore_repeat/stop")
    .hand(Handoff::Open),
    act(
        "txn",
        "respond_repeat",
        "txn.respond_repeat",
        &[
            req("day", Ty::Text),
            req("decision", Ty::OneOf(&["add", "change", "skip"])),
            req("expected_rev", Ty::Int),
            req("id", Ty::Text),
            opt("payment", Ty::Object),
        ],
    )
    .pair("txn.restore_repeat/respond")
    .hand(Handoff::Open),
    act(
        "txn",
        "apply_repeat",
        "txn.apply_repeat",
        &[req("expected_rev", Ty::Int), req("id", Ty::Text)],
    )
    .pair("txn.restore_repeat/apply")
    .hand(Handoff::Open),
    act(
        "txn",
        "import_repeat",
        "txn.import_repeat",
        &[req("item", Ty::Object)],
    )
    .pair("txn.restore_repeat/import")
    .hand(Handoff::Open),
    restore_repeat("add", "txn.add_repeat"),
    restore_repeat("edit", "txn.edit_repeat"),
    restore_repeat("stop", "txn.stop_repeat"),
    restore_repeat("respond", "txn.respond_repeat"),
    restore_repeat("apply", "txn.apply_repeat"),
    restore_repeat("import", "txn.import_repeat"),
    act(
        "rule",
        "add",
        "rule.add",
        &[
            opt("account_id", Ty::NullableText),
            opt("action_json", Ty::Object),
            opt("category_id", Ty::NullableText),
            opt("display_name", Ty::NullableText),
            opt("enabled", Ty::Bool),
            mint("id"),
            req("match", Ty::OneOf(&lookups::RuleMatchMode::CODES)),
            opt("max", Ty::Int),
            opt("min", Ty::Int),
            opt("position", Ty::Num),
            opt("scope", Ty::OneOf(&lookups::RULE_SCOPE)),
            req("text", Ty::Text),
        ],
    )
    .here(&[Scope::Account])
    .pair("rule.delete")
    .say("create", &["rule"])
    .names(&[
        ("category_id", &["category"]),
        ("match", &["match"]),
        ("text", &["name"]),
    ]),
    act(
        "rule",
        "edit",
        "rule.edit",
        &[
            opt("account_id", Ty::NullableText),
            opt("action_json", Ty::Object),
            opt("category_id", Ty::NullableText),
            opt("display_name", Ty::NullableText),
            opt("enabled", Ty::Bool),
            opt("expected_current", Ty::Object),
            req("id", Ty::Text),
            opt("match", Ty::OneOf(&lookups::RuleMatchMode::CODES)),
            opt("max", Ty::Int),
            opt("min", Ty::Int),
            opt("position", Ty::Num),
            opt("scope", Ty::OneOf(&lookups::RULE_SCOPE)),
            opt("text", Ty::Text),
        ],
    )
    .pair("rule.edit")
    .say("edit", &["rule"])
    .names(&[
        ("category_id", &["category"]),
        ("position", &["position"]),
        ("text", &["name"]),
    ]),
    act("rule", "delete", "rule.delete", &[req("id", Ty::Text)])
        .pair("rule.add")
        .say("delete", &["rule"]),
    act(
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
        "txn",
        "add",
        "txn.add",
        &[
            req("account_id", Ty::Text),
            req("amount_minor", Ty::Int),
            opt("arrived_label", Ty::Text),
            opt("arrived_via", Ty::OneOf(&["csv"])),
            opt("category_id", Ty::Text),
            opt("check_number", Ty::NullableText),
            mint("id"),
            opt("memo", Ty::Text),
            opt("original_amount_minor", Ty::Int),
            opt("original_currency", Ty::Text),
            req("posted_on", Ty::Text),
            opt("splits", Ty::List),
            opt("status", Ty::OneOf(&lookups::TXN_INPUT_STATUS)),
            opt("title", Ty::Text),
            opt("value_date", Ty::NullableText),
        ],
    )
    .here(&[Scope::Account, Scope::Day, Scope::Person])
    .with(&["edge.add"])
    .pair("entity.trash")
    .say("create", &["transaction"])
    .names(&[
        ("account_id", &["account"]),
        ("amount_minor", &["amount"]),
        ("category_id", &["category"]),
        ("posted_on", &["date"]),
        ("title", &["name"]),
    ]),
    act(
        "txn",
        "import",
        "txn.import",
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
        "txn",
        "edit",
        "txn.edit",
        &[
            opt("account_id", Ty::Text),
            opt("amount_minor", Ty::Int),
            opt("check_number", Ty::NullableText),
            opt("expected_rev", Ty::Int),
            req("id", Ty::Text),
            opt("memo", Ty::NullableText),
            opt("original_amount_minor", Ty::Int),
            opt("original_currency", Ty::NullableText),
            opt("posted_on", Ty::Text),
            opt("splits", Ty::List),
            opt("status", Ty::OneOf(&lookups::TXN_INPUT_STATUS)),
            opt("title", Ty::Text),
            opt("value_date", Ty::NullableText),
        ],
    )
    .say("edit", &["transaction"])
    .names(&[
        ("account_id", &["account"]),
        ("amount_minor", &["amount"]),
        ("posted_on", &["date"]),
        ("status", &["status"]),
        ("title", &["name"]),
    ]),
    act(
        "txn",
        "categorize",
        "txn.categorize",
        &[
            req("category_id", Ty::NullableText),
            opt("expected_rev", Ty::Int),
            screen("expected_unfiled", Ty::Object),
            req("ids", Ty::List),
        ],
    )
    .set()
    .say("categorize", &["transaction"])
    .names(&[("category_id", &["category"])]),
    act(
        "txn",
        "split",
        "txn.split",
        &[
            opt("expected_rev", Ty::Int),
            req("id", Ty::Text),
            req("parts", Ty::List),
        ],
    )
    .say_q("edit", &["transaction"], "split"),
    act(
        "txn",
        "transfer",
        "txn.transfer",
        &[
            req("account_id", Ty::Text),
            req("amount_minor", Ty::Int),
            opt("from_rev", Ty::Int),
            mint_req("id"),
            opt("memo", Ty::Text),
            req("other_id", Ty::Text),
            req("posted_on", Ty::Text),
            opt("title", Ty::Text),
            req("to_account_id", Ty::Text),
            opt("to_amount_minor", Ty::Int),
            opt("to_rev", Ty::Int),
        ],
    )
    .pair("entity.trash")
    .hand(Handoff::Open),
    act(
        "txn",
        "link_transfer",
        "txn.link_transfer",
        &[req("id", Ty::Text), req("other_id", Ty::Text)],
    )
    .pair("txn.unlink_transfer")
    .hand(Handoff::Open),
    act(
        "txn",
        "unlink_transfer",
        "txn.unlink_transfer",
        &[req("id", Ty::Text)],
    )
    .pair("txn.link_transfer")
    .say_q("unlink", &["transaction"], "transfer"),
    act(
        "txn",
        "confirm_match",
        "txn.confirm_match",
        &[req("hand_id", Ty::Text), req("statement_id", Ty::Text)],
    )
    .hand(Handoff::Open),
    act(
        "txn",
        "dismiss_match",
        "txn.dismiss_match",
        &[req("hand_id", Ty::Text), req("statement_id", Ty::Text)],
    )
    .pair("txn.reconsider_match")
    .hand(Handoff::Open),
    act(
        "txn",
        "reconsider_match",
        "txn.reconsider_match",
        &[req("hand_id", Ty::Text), req("statement_id", Ty::Text)],
    )
    .pair("txn.dismiss_match")
    .hand(Handoff::Open),
    act(
        "txn",
        "export_csv",
        "txn.export_csv",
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
        "txn",
        "export_json",
        "txn.export_json",
        &[
            opt("account_id", Ty::NullableText),
            opt("include_trashed", Ty::Bool),
        ],
    )
    .irreversible()
    .owner()
    .hand(Handoff::OwnerCheck),
    act(
        "container",
        "create",
        "container.create",
        &[
            opt("color", Ty::NullableText),
            opt("icon", Ty::NullableText),
            mint("id"),
            req("kind", Ty::OneOf(&lookups::CONTAINER_KIND)),
            opt("parent", Ty::NullableText),
            opt("position", Ty::Num),
            req("title", Ty::Text),
        ],
    )
    .here(&[Scope::Home])
    .pair("entity.trash")
    .say("create", &["folder", "notebook", "album", "list"])
    .names(&[("parent", &["area", "parent"]), ("title", &["name"])]),
    act(
        "container",
        "move",
        "container.move",
        &[
            req("id", Ty::Text),
            opt("parent", Ty::NullableText),
            opt("position", Ty::Num),
        ],
    )
    .say_q("edit", &["folder", "notebook", "album", "list"], "position"),
    act(
        "container",
        "style",
        "container.style",
        &[
            opt("color", Ty::NullableText),
            opt("icon", Ty::NullableText),
            req("id", Ty::Text),
        ],
    )
    .say_q("edit", &["folder", "notebook", "album", "list"], "color"),
    act(
        "album",
        "set_cover",
        "album.set_cover",
        &[req("id", Ty::Text), opt("photo_id", Ty::NullableText)],
    )
    .say_q("edit", &["album"], "cover"),
    act(
        "entity",
        "trash",
        "entity.trash",
        &[opt("id", Ty::Text), opt("ids", Ty::List)],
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
            "list",
            "account",
            "category",
        ],
    ),
    act(
        "entity",
        "restore",
        "entity.restore",
        &[opt("id", Ty::Text), opt("ids", Ty::List)],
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
            "list",
            "account",
        ],
    ),
    act(
        "entity",
        "move",
        "entity.move",
        &[
            opt("id", Ty::Text),
            opt("ids", Ty::List),
            opt("parent", Ty::NullableText),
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
            "list",
            "account",
        ],
        "title",
    )
    .names(&[("title", &["name"])]),
    act("entity", "purge", "entity.purge", &[req("id", Ty::Text)])
        .irreversible()
        .outlined()
        .hand(Handoff::Destructive),
    act(
        "entity",
        "empty_trash",
        "entity.empty_trash",
        &[
            opt("after", Ty::Text),
            opt("defer_collect", Ty::Bool),
            opt("due_only", Ty::Bool),
            opt("kind", Ty::Text),
            opt("kinds", Ty::List),
            opt("limit", Ty::Int),
            opt("with_kind", Ty::Text),
        ],
    )
    .irreversible()
    .outlined()
    .hand(Handoff::Destructive),
    act(
        "flag",
        "set",
        "flag.set",
        &[
            req("flag", Ty::OneOf(&["starred", "archived"])),
            opt("id", Ty::Text),
            opt("ids", Ty::List),
        ],
    )
    .q("starred")
    .set()
    .pair("flag.clear/starred")
    .say(
        "star",
        &["document", "locker_item", "note", "person", "photo", "task"],
    )
    .fixed(&[("flag", "\"starred\"")]),
    act(
        "flag",
        "set",
        "flag.set",
        &[
            req("flag", Ty::OneOf(&["starred", "archived"])),
            opt("id", Ty::Text),
            opt("ids", Ty::List),
        ],
    )
    .q("archived")
    .set()
    .pair("flag.clear/archived")
    .say("archive", &["locker_item", "account", "category", "photo"])
    .fixed(&[("flag", "\"archived\"")]),
    act(
        "flag",
        "clear",
        "flag.clear",
        &[
            req("flag", Ty::OneOf(&["starred", "archived"])),
            opt("id", Ty::Text),
            opt("ids", Ty::List),
        ],
    )
    .q("starred")
    .set()
    .pair("flag.set/starred")
    .say(
        "unstar",
        &["document", "locker_item", "note", "person", "photo", "task"],
    )
    .fixed(&[("flag", "\"starred\"")]),
    act(
        "flag",
        "clear",
        "flag.clear",
        &[
            req("flag", Ty::OneOf(&["starred", "archived"])),
            opt("id", Ty::Text),
            opt("ids", Ty::List),
        ],
    )
    .q("archived")
    .set()
    .pair("flag.set/archived")
    .say(
        "unarchive",
        &["locker_item", "account", "category", "photo"],
    )
    .fixed(&[("flag", "\"archived\"")]),
    act(
        "tag",
        "add",
        "tag.add",
        &[
            screen("expected_tag", Ty::NullableText),
            opt("id", Ty::Text),
            opt("ids", Ty::List),
            req("label", Ty::Text),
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
    )
    .names(&[("label", &["label"])]),
    act(
        "tag",
        "remove",
        "tag.remove",
        &[
            screen("expected_tag", Ty::NullableText),
            opt("id", Ty::Text),
            opt("ids", Ty::List),
            req("label", Ty::Text),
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
    )
    .names(&[("label", &["label"])]),
    act(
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
    .names(&[("from", &["to"])])
    .fixed(&[("rel", "\"contains\"")]),
    act(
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
    .names(&[("from", &["from"])])
    .fixed(&[("rel", "\"contains\"")]),
    act(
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
        "link",
        "add_mention",
        "link.add_mention",
        &[req("source", Ty::Text), req("target", Ty::Text)],
    )
    .hand(Handoff::Open),
    act(
        "link",
        "remove_mention",
        "link.remove_mention",
        &[req("source", Ty::Text), req("target", Ty::Text)],
    )
    .hand(Handoff::Open),
    act(
        "photo",
        "mark_gone",
        "photo.mark_gone",
        &[req("ids", Ty::List)],
    )
    .hand(Handoff::Open),
    act(
        "photo",
        "keep_here",
        "photo.keep_here",
        &[req("ids", Ty::List)],
    )
    .hand(Handoff::Open),
    act(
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
        "history",
        "keep_version",
        "history.keep_version",
        &[req("fields", Ty::Object), req("id", Ty::Text)],
    )
    .hand(Handoff::Open),
    act(
        "history",
        "restore_version",
        "history.restore_version",
        &[req("id", Ty::Text), req("seq", Ty::Int)],
    )
    .hand(Handoff::Open),
    act("vault", "rename", "vault.rename", &[req("name", Ty::Text)])
        .pair("vault.rename")
        .hand(Handoff::Open),
    act("vault", "export_all", "vault.export_all", &[])
        .irreversible()
        .owner()
        .hand(Handoff::OwnerCheck),
    act(
        "event",
        "propose",
        "event.propose",
        &[
            opt("arrived_label", Ty::Text),
            opt("arrived_via", Ty::OneOf(&lookups::ARRIVAL_VIA)),
            opt("attachments", Ty::List),
            opt("availability", Ty::OneOf(&lookups::EVENT_AVAILABILITY)),
            opt("busy", Ty::Bool),
            opt("calendar_id", Ty::Text),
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
    .here(&[Scope::Home, Scope::Day, Scope::Person])
    .with(&["edge.add"])
    .pair("entity.trash")
    .say("create", &["event"])
    .names(&[
        ("description", &["description"]),
        ("ends", &["duration"]),
        ("starts", &["date", "start"]),
        ("title", &["name"]),
    ]),
    act(
        "event",
        "propose",
        "event.propose",
        &[
            opt("arrived_label", Ty::Text),
            opt("arrived_via", Ty::OneOf(&lookups::ARRIVAL_VIA)),
            opt("attachments", Ty::List),
            opt("availability", Ty::OneOf(&lookups::EVENT_AVAILABILITY)),
            opt("busy", Ty::Bool),
            opt("calendar_id", Ty::Text),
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
        "event",
        "import_ics",
        "event.import_ics",
        &[
            opt("calendar_id", Ty::Text),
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
        "event",
        "add_guest",
        "event.add_guest",
        &[
            opt("address", Ty::Text),
            req("id", Ty::Text),
            opt("name", Ty::NullableText),
            opt("organizer", Ty::Bool),
            opt("person_id", Ty::Text),
            opt("role", Ty::OneOf(&lookups::GuestRole::CODES)),
            opt("status", Ty::OneOf(&lookups::GuestStatus::CODES)),
        ],
    )
    .say_q("edit", &["event"], "guest"),
    act(
        "event",
        "edit",
        "event.edit",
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
            screen("inline", Ty::Bool),
            opt("lat", Ty::Num),
            opt("location", Ty::NullableText),
            opt("lon", Ty::Num),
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
    .say("edit", &["event"])
    .names(&[
        ("description", &["description"]),
        ("ends", &["duration"]),
        ("title", &["name"]),
    ]),
    act(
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
        "event",
        "cancel",
        "event.cancel",
        &[opt("expected_rev", Ty::Int), req("id", Ty::Text)],
    )
    .say("cancel", &["event"]),
    act(
        "event",
        "respond",
        "event.respond",
        &[
            opt("address", Ty::Text),
            req("id", Ty::Text),
            opt("person_id", Ty::Text),
            req("status", Ty::OneOf(&lookups::GUEST_RESPONSE)),
        ],
    )
    .say("respond", &["event"])
    .names(&[("status", &["answer"])]),
    act(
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
        "task",
        "add",
        "task.add",
        &[
            opt("anchor", Ty::OneOf(&lookups::RecurrenceAnchor::CODES)),
            screen("capture", Ty::Object),
            opt("description", Ty::NullableText),
            opt("done_at", Ty::NullableText),
            opt("due", Ty::NullableText),
            mint("id"),
            opt("location_lat", Ty::Num),
            opt("location_lon", Ty::Num),
            opt("location_name", Ty::NullableText),
            opt("location_proximity", Ty::NullableOneOf(&["enter", "leave"])),
            opt("location_radius_m", Ty::Num),
            opt("parent_id", Ty::NullableText),
            opt("position", Ty::Num),
            opt("priority", Ty::Int),
            opt("reminders", Ty::List),
            opt("rule", Ty::NullableText),
            opt("scheduled_on", Ty::NullableText),
            opt("section_id", Ty::NullableText),
            req("title", Ty::Text),
            opt("url", Ty::NullableText),
            opt("zone", Ty::NullableText),
        ],
    )
    .here(&[Scope::Home, Scope::Day, Scope::Person])
    .with(&["edge.add"])
    .pair("entity.trash")
    .say("create", &["task"])
    .names(&[
        ("anchor", &["anchor"]),
        ("description", &["description"]),
        ("due", &["date", "due"]),
        ("parent_id", &["list", "parent"]),
        ("priority", &["priority"]),
        ("rule", &["rule"]),
        ("title", &["name"]),
    ]),
    act(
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
    .say("edit", &["task"])
    .names(&[
        ("description", &["description"]),
        ("due", &["date"]),
        ("priority", &["priority"]),
        ("title", &["name"]),
    ]),
    act(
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
    .say("reschedule", &["task"])
    .names(&[
        ("description", &["description"]),
        ("due", &["date"]),
        ("priority", &["priority"]),
        ("title", &["name"]),
    ]),
    act("task", "complete", "task.complete", &[req("id", Ty::Text)])
        .pair("task.reopen")
        .say("complete", &["task"]),
    act(
        "task",
        "reopen",
        "task.reopen",
        &[
            req("id", Ty::Text),
            opt("next_due", Ty::Text),
            opt("next_id", Ty::Text),
        ],
    )
    .pair("task.complete")
    .say("reopen", &["task"]),
    act("task", "cancel", "task.cancel", &[req("id", Ty::Text)]).say("cancel", &["task"]),
    act(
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
        "task_list",
        "section_remove",
        "task_list.section_remove",
        &[req("id", Ty::Text), req("section_id", Ty::Text)],
    )
    .hand(Handoff::Open),
    act(
        "task_filter",
        "create",
        "task_filter.create",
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
        "note",
        "create",
        "note.create",
        &[
            opt("body", Ty::Text),
            opt("format", Ty::OneOf(&lookups::NOTE_FORMAT)),
            mint("id"),
            opt("journal_on", Ty::NullableText),
            opt("mood", Ty::NullableText),
            opt("notebook_id", Ty::NullableText),
            opt("properties", Ty::Object),
            req("title", Ty::Text),
        ],
    )
    .here(&[Scope::Home, Scope::Member, Scope::Person, Scope::Day])
    .with(&["edge.add"])
    .pair("entity.trash")
    .say("create", &["note"])
    .names(&[
        ("body", &["body"]),
        ("notebook_id", &["notebook"]),
        ("title", &["name"]),
    ]),
    act(
        "note",
        "edit",
        "note.edit",
        &[
            opt("body", Ty::Text),
            opt("expected_rev", Ty::Int),
            opt("format", Ty::OneOf(&lookups::NOTE_FORMAT)),
            req("id", Ty::Text),
            opt("journal_on", Ty::NullableText),
            opt("mood", Ty::NullableText),
            opt("properties", Ty::Object),
            opt("title", Ty::Text),
        ],
    )
    .say("edit", &["note"])
    .names(&[("body", &["body"]), ("title", &["name"])]),
    act(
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
        "note",
        "asset_remove",
        "note.asset_remove",
        &[req("asset_id", Ty::Text), req("id", Ty::Text)],
    )
    .pair("note.asset_add")
    .hand(Handoff::Open),
    act(
        "note",
        "asset_reorder",
        "note.asset_reorder",
        &[req("id", Ty::Text), req("order", Ty::List)],
    )
    .hand(Handoff::Open),
    act(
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
        "note",
        "export",
        "note.export",
        &[opt("notebook_id", Ty::NullableText)],
    )
    .irreversible()
    .owner()
    .hand(Handoff::OwnerCheck),
    act(
        "note",
        "restore_version",
        "note.restore_version",
        &[req("id", Ty::Text), req("seq", Ty::Int)],
    )
    .say_q("restore", &["note"], "version"),
    act(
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
            opt("folder_id", Ty::NullableText),
            opt("home", Ty::NullableText),
            mint("id"),
            req("media_type", Ty::Text),
            opt("original_name", Ty::NullableText),
            opt("size", Ty::Int),
            opt("text", Ty::Text),
            req("title", Ty::Text),
        ],
    )
    .here(&[Scope::Home, Scope::Member, Scope::Person])
    .with(&["edge.add"])
    .pair("entity.trash")
    .hand(Handoff::PickFile),
    act(
        "document",
        "create_text",
        "document.create_text",
        &[
            opt("body_text", Ty::Text),
            opt("folder_id", Ty::NullableText),
            mint("id"),
            opt("media_type", Ty::OneOf(&["text/plain", "text/markdown"])),
            req("title", Ty::Text),
        ],
    )
    .here(&[Scope::Home, Scope::Member, Scope::Person])
    .with(&["edge.add"])
    .pair("entity.trash")
    .say("create", &["document"])
    .names(&[
        ("body_text", &["text"]),
        ("folder_id", &["folder"]),
        ("title", &["name"]),
    ]),
    act(
        "document",
        "edit",
        "document.edit",
        &[
            opt("body_text", Ty::Text),
            opt("expected_rev", Ty::Int),
            opt("expires_on", Ty::NullableText),
            req("id", Ty::Text),
            opt("title", Ty::Text),
        ],
    )
    .say("edit", &["document"])
    .names(&[("body_text", &["text"]), ("title", &["name"])]),
    act(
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
        "document",
        "create_pdf",
        "document.create_pdf",
        &[
            opt("folder_id", Ty::NullableText),
            mint_req("id"),
            req("sources", Ty::List),
            req("title", Ty::Text),
        ],
    )
    .pair("entity.trash")
    .hand(Handoff::Open),
    act(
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
        "document",
        "replace",
        "document.replace",
        &[
            req("blob", Ty::Text),
            opt("expires_on", Ty::NullableText),
            req("id", Ty::Text),
            opt("media_type", Ty::Text),
            opt("size", Ty::Int),
            opt("text", Ty::Text),
            opt("title", Ty::Text),
        ],
    )
    .hand(Handoff::PickFile),
    act(
        "document",
        "restore_version",
        "document.restore_version",
        &[req("id", Ty::Text), req("seq", Ty::Int)],
    )
    .say_q("restore", &["document"], "version"),
    act(
        "document",
        "export_zip",
        "document.export_zip",
        &[opt("folder_id", Ty::NullableText)],
    )
    .irreversible()
    .owner()
    .hand(Handoff::OwnerCheck),
    act(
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
            opt("home", Ty::NullableText),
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
        "photo",
        "edit",
        "photo.edit",
        &[
            opt("edit_params", Ty::Object),
            opt("edited_from", Ty::NullableText),
            opt("expected_rev", Ty::Int),
            req("id", Ty::Text),
            opt("lat", Ty::Num),
            opt("lon", Ty::Num),
            opt("offset_min", Ty::Int),
            opt("taken_at", Ty::NullableText),
        ],
    )
    .say("edit", &["photo"]),
    act(
        "photo",
        "set_place",
        "photo.set_place",
        &[
            opt("expected_rev", Ty::Int),
            req("id", Ty::Text),
            opt("place_id", Ty::NullableText),
        ],
    )
    .say_q("edit", &["photo"], "place"),
    act(
        "photo",
        "export_zip",
        "photo.export_zip",
        &[opt("album_id", Ty::NullableText)],
    )
    .irreversible()
    .owner()
    .hand(Handoff::OwnerCheck),
    act(
        "place",
        "add",
        "place.add",
        &[
            opt("address", Ty::NullableText),
            mint("id"),
            opt("lat", Ty::Num),
            opt("lon", Ty::Num),
            req("title", Ty::Text),
            opt("zone", Ty::NullableText),
        ],
    )
    .pair("entity.trash")
    .hand(Handoff::Open),
    act(
        "place",
        "edit",
        "place.edit",
        &[
            opt("address", Ty::NullableText),
            req("id", Ty::Text),
            opt("lat", Ty::Num),
            opt("lon", Ty::Num),
            opt("title", Ty::Text),
            opt("zone", Ty::NullableText),
        ],
    )
    .hand(Handoff::Open),
    act(
        "place",
        "locate",
        "place.locate",
        &[req("id", Ty::Text), opt("locality", Ty::NullableText)],
    )
    .hand(Handoff::Open),
    act(
        "place",
        "merge",
        "place.merge",
        &[req("from", Ty::Text), req("into", Ty::Text)],
    )
    .irreversible()
    .outlined()
    .hand(Handoff::Destructive),
    act(
        "person",
        "add",
        "person.add",
        &[
            opt("cadence_days", Ty::Int),
            opt("department", Ty::Text),
            opt("family", Ty::Text),
            opt("form", Ty::Text),
            opt("given", Ty::Text),
            mint("id"),
            opt("list_id", Ty::Text),
            opt("met", Ty::Text),
            opt("middle", Ty::Text),
            opt("nickname", Ty::Text),
            opt("notes", Ty::Text),
            opt("org", Ty::Text),
            opt("phonetic", Ty::Text),
            opt("prefix", Ty::Text),
            opt("role", Ty::Text),
            opt("suffix", Ty::Text),
            req("title", Ty::Text),
        ],
    )
    .here(&[Scope::Home])
    .pair("entity.trash")
    .say("create", &["person"])
    .names(&[
        ("cadence_days", &["cadence"]),
        ("nickname", &["nickname"]),
        ("role", &["role"]),
        ("title", &["name"]),
    ]),
    act(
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
    .say("edit", &["person"])
    .names(&[
        ("cadence_days", &["cadence"]),
        ("met", &["met"]),
        ("nickname", &["nickname"]),
        ("role", &["role"]),
        ("title", &["name"]),
    ]),
    act(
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
    .say_q("edit", &["person"], "cadence")
    .names(&[
        ("cadence_days", &["cadence"]),
        ("met", &["met"]),
        ("nickname", &["nickname"]),
        ("role", &["role"]),
        ("title", &["name"]),
    ]),
    act(
        "person",
        "add_date",
        "person.add_date",
        &[
            req("date", Ty::Text),
            req("id", Ty::Text),
            opt("kind", Ty::Text),
            opt("label", Ty::Text),
            opt("reminders", Ty::List),
        ],
    )
    .hand(Handoff::Open),
    act(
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
        "person",
        "remove_date",
        "person.remove_date",
        &[req("date_id", Ty::Text)],
    )
    .hand(Handoff::Open),
    act(
        "person",
        "add_note",
        "person.add_note",
        &[
            req("id", Ty::Text),
            opt("note_id", Ty::Text),
            opt("text", Ty::Text),
            opt("title", Ty::Text),
            opt("body", Ty::Text),
        ],
    )
    .here(&[Scope::Person])
    .pair("entity.trash")
    .say_q("create", &["note"], "person"),
    act(
        "person",
        "add_relationship",
        "person.add_relationship",
        &[
            req("id", Ty::Text),
            req("kind", Ty::Text),
            req("name", Ty::Text),
            opt("pet", Ty::Text),
            opt("related_id", Ty::Text),
        ],
    )
    .pair("person.set_relationship")
    .hand(Handoff::Open),
    act(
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
        "person",
        "save_contact_point",
        "person.save_contact_point",
        &[
            req("id", Ty::Text),
            req("kind", Ty::Text),
            opt("label", Ty::NullableText),
            opt("point_id", Ty::Text),
            opt("preferred", Ty::Bool),
            req("value", Ty::Text),
        ],
    )
    .hand(Handoff::Open),
    act(
        "person",
        "remove_contact_point",
        "person.remove_contact_point",
        &[req("point_id", Ty::Text)],
    )
    .hand(Handoff::Open),
    act(
        "person",
        "prefer_contact_point",
        "person.prefer_contact_point",
        &[req("point_id", Ty::Text), opt("preferred", Ty::Bool)],
    )
    .hand(Handoff::Open),
    act(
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
        "person",
        "reorder_contact_points",
        "person.reorder_contact_points",
        &[req("id", Ty::Text), req("order", Ty::List)],
    )
    .hand(Handoff::Open),
    act(
        "person",
        "set_avatar",
        "person.set_avatar",
        &[opt("blob", Ty::NullableText), req("id", Ty::Text)],
    )
    .hand(Handoff::Open),
    act(
        "person",
        "move",
        "person.move",
        &[req("id", Ty::Text), opt("list_id", Ty::NullableText)],
    )
    .say("add_to", &["person"])
    .names(&[("list_id", &["to", "from"])]),
    act(
        "person",
        "merge",
        "person.merge",
        &[req("from", Ty::Text), req("into", Ty::Text)],
    )
    .irreversible()
    .outlined()
    .hand(Handoff::Destructive),
    act(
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
        "touch",
        "log",
        "touch.log",
        &[
            opt("ends", Ty::Text),
            mint("id"),
            req("kind", Ty::Text),
            opt("notes", Ty::Text),
            opt("offset_min", Ty::Int),
            req("people", Ty::List),
            opt("place_id", Ty::Text),
            opt("starts", Ty::Text),
        ],
    )
    .here(&[Scope::Person, Scope::Day])
    .with(&["edge.add"])
    .pair("entity.trash")
    .say("log", &["person"]),
    act(
        "touch",
        "edit",
        "touch.edit",
        &[
            opt("ends", Ty::NullableText),
            opt("expected_rev", Ty::Int),
            req("id", Ty::Text),
            opt("kind", Ty::Text),
            opt("notes", Ty::NullableText),
            opt("offset_min", Ty::Int),
            opt("people", Ty::List),
            opt("place_id", Ty::NullableText),
            opt("starts", Ty::Text),
        ],
    )
    .hand(Handoff::Open),
    act(
        "medicine",
        "add",
        "medicine.add",
        &[
            mint_req("id"),
            req("name", Ty::Text),
            opt("low_at", Ty::Int),
            opt("alert", Ty::Bool),
            opt("zone", Ty::Text),
            req("plan", Ty::Object),
        ],
    )
    .pair("entity.trash")
    .hand(Handoff::Open),
    act(
        "medicine",
        "edit",
        "medicine.edit",
        &[
            req("id", Ty::Text),
            req("expected_rev", Ty::Int),
            opt("zone", Ty::Text),
            opt("plan", Ty::Object),
            opt("name", Ty::Text),
            opt("alert", Ty::Bool),
            opt("supply", Ty::Int),
            opt("low_at", Ty::Int),
        ],
    )
    .hand(Handoff::Open),
    act(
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
            req("name", Ty::Text),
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
            req("name", Ty::Text),
            opt("amount", Ty::NullableText),
            opt("kcal", Ty::Num),
            opt("protein_g", Ty::Num),
            opt("carbs_g", Ty::Num),
            opt("fat_g", Ty::Num),
        ],
    )
    .hand(Handoff::Open),
    act(
        "reading",
        "log",
        "reading.log",
        &[
            mint_req("id"),
            req("at", Ty::Text),
            req("offset_min", Ty::Int),
            req("size", Ty::OneOf(&["glass", "bottle", "other"])),
            opt("ml", Ty::Int),
        ],
    )
    .pair("entity.trash")
    .with(&["reading.add"])
    .hand(Handoff::Open),
    act(
        "reading",
        "remove",
        "reading.remove",
        &[req("id", Ty::Text), req("expected_rev", Ty::Int)],
    )
    .pair("reading.restore")
    .with(&["entity.trash"])
    .hand(Handoff::Open),
    act(
        "reading",
        "restore",
        "reading.restore",
        &[req("id", Ty::Text), req("expected_rev", Ty::Int)],
    )
    .pair("reading.remove")
    .with(&["entity.restore"])
    .hand(Handoff::Open),
    act(
        "workout",
        "add",
        "workout.add",
        &[
            mint_req("id"),
            req("starts", Ty::Text),
            opt("ends", Ty::Text),
            opt("title", Ty::Text),
            opt("offset_min", Ty::Int),
            req("exercises", Ty::List),
        ],
    )
    .pair("entity.trash")
    .with(&["workout.log"])
    .hand(Handoff::Open),
    act(
        "workout",
        "save",
        "workout.save",
        &[
            req("id", Ty::Text),
            req("expected_rev", Ty::Int),
            opt("ends", Ty::Text),
            req("exercises", Ty::List),
        ],
    )
    .with(&["workout.edit"])
    .hand(Handoff::Open),
    act(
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
        "workout",
        "log",
        "workout.log",
        &[
            opt("climb_m", Ty::Num),
            opt("distance_m", Ty::Num),
            opt("ends", Ty::Text),
            opt("energy_kcal", Ty::Num),
            opt("heart_bpm", Ty::Int),
            mint("id"),
            opt("moving_s", Ty::Int),
            opt("notes", Ty::Text),
            opt("offset_min", Ty::Int),
            opt("place_id", Ty::Text),
            opt("recorded_by", Ty::Text),
            req("starts", Ty::Text),
            opt("title", Ty::Text),
            opt("type", Ty::Text),
            opt("with", Ty::List),
        ],
    )
    .here(&[Scope::Person, Scope::Day])
    .with(&["edge.add"])
    .pair("entity.trash")
    .say("create", &["workout"])
    .names(&[
        ("climb_m", &["climb"]),
        ("distance_m", &["distance"]),
        ("ends", &["end"]),
        ("energy_kcal", &["energy"]),
        ("heart_bpm", &["heart_rate"]),
        ("moving_s", &["moving"]),
        ("starts", &["date", "start"]),
        ("title", &["name"]),
        ("type", &["type"]),
    ]),
    act(
        "workout",
        "edit",
        "workout.edit",
        &[
            opt("climb_m", Ty::Num),
            opt("distance_m", Ty::Num),
            opt("ends", Ty::NullableText),
            opt("energy_kcal", Ty::Num),
            opt("expected_rev", Ty::Int),
            opt("heart_bpm", Ty::Int),
            req("id", Ty::Text),
            opt("moving_s", Ty::Int),
            opt("notes", Ty::NullableText),
            opt("offset_min", Ty::Int),
            opt("place_id", Ty::NullableText),
            opt("recorded_by", Ty::NullableText),
            opt("starts", Ty::Text),
            opt("title", Ty::Text),
            opt("type", Ty::Text),
            opt("with", Ty::List),
        ],
    )
    .say("edit", &["workout"])
    .names(&[
        ("climb_m", &["climb"]),
        ("distance_m", &["distance"]),
        ("ends", &["end"]),
        ("energy_kcal", &["energy"]),
        ("heart_bpm", &["heart_rate"]),
        ("moving_s", &["moving"]),
        ("starts", &["date", "start"]),
        ("title", &["name"]),
        ("type", &["type"]),
    ]),
    act(
        "workout_kind",
        "add",
        "workout_kind.add",
        &[req("title", Ty::Text)],
    )
    .pair("entity.purge")
    .hand(Handoff::Open),
    act(
        "reading",
        "add",
        "reading.add",
        &[
            req("at", Ty::Text),
            opt("context", Ty::Text),
            mint("id"),
            req("metric", Ty::Text),
            opt("offset_min", Ty::Int),
            opt("person_id", Ty::Text),
            opt("sleep_on", Ty::NullableText),
            req("value", Ty::Num),
            opt("value2", Ty::Num),
        ],
    )
    .here(&[Scope::Day])
    .pair("entity.trash")
    .hand(Handoff::Open),
    act(
        "reading",
        "edit",
        "reading.edit",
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
        "measurement",
        "log",
        "measurement.log",
        &[
            opt("day", Ty::Text),
            opt("id", Ty::Text),
            opt("metric", Ty::Text),
            opt("person_id", Ty::Text),
            req("value", Ty::Num),
        ],
    )
    .here(&[Scope::Day])
    .pair("measurement.clear")
    .say("create", &["daily_figure"])
    .names(&[
        ("day", &["date", "day"]),
        ("metric", &["name", "metric"]),
        ("value", &["value"]),
    ]),
    act(
        "measurement",
        "clear",
        "measurement.clear",
        &[
            opt("day", Ty::Text),
            opt("id", Ty::Text),
            opt("metric", Ty::Text),
            opt("person_id", Ty::Text),
        ],
    )
    .pair("measurement.log")
    .say("delete", &["daily_figure"]),
    act(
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
        "locker",
        "add_item",
        "locker.add_item",
        &[
            opt("arrived_label", Ty::Text),
            opt("arrived_via", Ty::OneOf(&lookups::ARRIVAL_VIA)),
            opt("compromised", Ty::Bool),
            opt("fields", Ty::List),
            mint_req("item_id"),
            opt("password_history", Ty::List),
            opt("reprompt", Ty::Bool),
            req("title", Ty::Text),
            req("type", Ty::OneOf(&lookups::LockerType::CODES)),
        ],
    )
    .pair("entity.trash")
    .say("create", &["locker_item"])
    .names(&[("title", &["name"]), ("type", &["type"])]),
    act(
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
        "locker",
        "edit_item",
        "locker.edit_item",
        &[
            opt("compromised", Ty::Bool),
            opt("expected_rev", Ty::Int),
            opt("fields", Ty::List),
            req("item_id", Ty::Text),
            opt("remove", Ty::List),
            opt("reprompt", Ty::Bool),
            opt("title", Ty::Text),
            opt("type", Ty::OneOf(&lookups::LockerType::CODES)),
        ],
    )
    .owner()
    .say("edit", &["locker_item"])
    .names(&[("title", &["name"])]),
    act(
        "locker",
        "duplicate_item",
        "locker.duplicate_item",
        &[
            opt("fields", Ty::List),
            req("item_id", Ty::Text),
            mint_req("new_item_id"),
        ],
    )
    .pair("entity.trash")
    .hand(Handoff::Open),
    act(
        "locker",
        "set_field",
        "locker.set_field",
        &[
            opt("blob", Ty::Text),
            opt("changed", Ty::Bool),
            opt("field_id", Ty::Text),
            opt("field_key", Ty::Text),
            req("item_id", Ty::Text),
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
        "locker",
        "remove_field",
        "locker.remove_field",
        &[req("field_id", Ty::Text), req("item_id", Ty::Text)],
    )
    .say_q("delete", &["locker_item"], "field"),
    act(
        "locker",
        "set_passkey",
        "locker.set_passkey",
        &[
            opt("algorithm", Ty::Text),
            opt("credential_id", Ty::Text),
            opt("display_name", Ty::Text),
            req("item_id", Ty::Text),
            opt("key_id", Ty::Text),
            opt("passkey_id", Ty::Text),
            opt("private_key", Ty::Text),
            req("rp_id", Ty::Text),
            opt("rp_name", Ty::Text),
            opt("sign_count", Ty::Int),
            opt("user_handle", Ty::Text),
            opt("user_name", Ty::Text),
        ],
    )
    .owner()
    .hand(Handoff::Open),
    act(
        "locker",
        "remove_passkey",
        "locker.remove_passkey",
        &[req("item_id", Ty::Text), req("passkey_id", Ty::Text)],
    )
    .hand(Handoff::Open),
    act(
        "locker",
        "totp_code",
        "locker.totp_code",
        &[opt("field_id", Ty::Text), req("item_id", Ty::Text)],
    )
    .irreversible()
    .owner()
    .card(Handoff::Reveal, "reveal", &["locker_item"]),
    act(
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
        "follow",
        "stop",
        "follow.stop",
        &[req("ref", Ty::Text), req("system", Ty::Text)],
    )
    .irreversible()
    .outlined()
    .hand(Handoff::Open),
    act(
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
        "thread",
        "rename",
        "thread.rename",
        &[req("id", Ty::Text), req("title", Ty::Text)],
    )
    .hand(Handoff::Open),
];
