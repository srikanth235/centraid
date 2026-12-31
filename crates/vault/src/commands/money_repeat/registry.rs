use crate::commands::{CommandDefinition, Idempotency};
use serde_json::{Value, json};
use std::sync::LazyLock;

fn payment() -> Value {
    json!({"type":"object", "additionalProperties":false, "required":["title","amount","flow"],
    "properties":{
       "title":{"type":"string","minLength":1,"maxLength":200},
       "amount":{"type":"string","minLength":1},
       "flow":{"type":"string","enum":["in","out"]},
       "to_amount":{"type":["string","null"],"minLength":1},
       "category_id":{"type":["string","null"],"minLength":1},
       "memo":{"type":["string","null"],"maxLength":2000}
    }})
}

fn term() -> Value {
    json!({"type":"object","additionalProperties":false,
    "required":["payment","mode","starts_on","rrule"],
    "properties":{
        "payment":payment(),"mode":{"enum":["auto","ask"]},
        "starts_on":{"type":"string","minLength":10,"maxLength":10},
        "rrule":{"type":"string","minLength":1,"maxLength":512}
    }})
}

fn target() -> Value {
    json!({"type":"object","additionalProperties":false,"required":["id","expected_rev"],
        "properties":{"id":{"type":"string","minLength":1},"expected_rev":{"type":"integer","minimum":1}}})
}

#[must_use]
pub fn definitions() -> Vec<CommandDefinition> {
    static TARGET: LazyLock<String> = LazyLock::new(|| target().to_string());
    static ADD: LazyLock<String> = LazyLock::new(|| {
        json!({
        "type":"object","additionalProperties":false,"required":["id","account_id","term"],
        "properties":{"id":{"type":"string","minLength":1},
            "account_id":{"type":"string","minLength":1},
            "to_account_id":{"type":["string","null"],"minLength":1},
            "source_id":{"type":["string","null"],"minLength":1},
            "term":term()}})
        .to_string()
    });
    static EDIT: LazyLock<String> = LazyLock::new(|| {
        let mut input = target();
        input["required"] = json!(["id", "expected_rev", "term"]);
        input["properties"]["term"] = term();
        input.to_string()
    });
    static RESPOND: LazyLock<String> = LazyLock::new(|| {
        let mut input = target();
        input["required"] = json!(["id", "expected_rev", "day", "decision"]);
        input["properties"]["day"] = json!({"type":"string","minLength":10,"maxLength":10});
        input["properties"]["decision"] = json!({"enum":["add","change","skip"]});
        input["properties"]["payment"] = payment();
        input.to_string()
    });
    static IMPORT: LazyLock<String> = LazyLock::new(|| {
        json!({
        "type":"object","additionalProperties":false,"required":["item"],
        "properties":{"item":{"type":"object","additionalProperties":false,"required":["schedule","terms","days"],
          "properties":{
            "schedule":{"type":"object","required":["id","account_id"]},
            "terms":{"type":"array","minItems":1,"items":{"type":"object","required":["effective_on","term"],
                "properties":{"effective_on":{"type":"string"},"term":term()}}},
            "days":{"type":"array","items":{"type":"object","required":["decision","day"]}}
          }}}}).to_string()
    });
    const CHECK: &[crate::commands::CommandCondition] = &[crate::commands::CommandCondition {
        predicate: "repeat_is_current_and_valid",
        check: super::check,
    }];
    vec![
        CommandDefinition::plain(
            "transaction.add_repeat",
            "transaction",
            &ADD,
            Idempotency::Once,
            CHECK,
            super::add,
        ),
        CommandDefinition::plain(
            "transaction.edit_repeat",
            "transaction",
            &EDIT,
            Idempotency::Idempotent,
            CHECK,
            super::edit,
        ),
        CommandDefinition::plain(
            "transaction.stop_repeat",
            "transaction",
            &TARGET,
            Idempotency::Idempotent,
            CHECK,
            super::stop,
        ),
        CommandDefinition::plain(
            "transaction.respond_repeat",
            "transaction",
            &RESPOND,
            Idempotency::Idempotent,
            CHECK,
            super::respond,
        ),
        CommandDefinition::plain(
            "transaction.apply_repeat",
            "transaction",
            &TARGET,
            Idempotency::Idempotent,
            CHECK,
            super::automatic::apply,
        ),
        CommandDefinition::plain(
            "transaction.restore_repeat",
            "transaction",
            &TARGET,
            Idempotency::Idempotent,
            CHECK,
            super::restore,
        ),
        CommandDefinition::plain(
            "transaction.import_repeat",
            "transaction",
            &IMPORT,
            Idempotency::Once,
            CHECK,
            super::portable::import,
        ),
    ]
}
