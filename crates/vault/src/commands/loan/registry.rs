use crate::commands::{CommandCondition, CommandDefinition, Idempotency, entity::STALE_GUARD};

use super::actions;

const CHECK: &[CommandCondition] = &[
    STALE_GUARD[0],
    STALE_GUARD[1],
    CommandCondition {
        predicate: "loan_terms_and_payment_are_current",
        check: actions::check,
    },
];

#[must_use]
pub fn definitions() -> Vec<CommandDefinition> {
    vec![
        CommandDefinition::plain(
            "account.set_loan",
            "account",
            r#"{
                "type":"object","additionalProperties":false,
                "required":["id","expected_rev"],
                "properties":{
                    "id":{"type":"string","minLength":1},
                    "expected_rev":{"type":"integer","minimum":0},
                    "clear":{"type":"boolean"},
                    "terms":{"type":"object","additionalProperties":false,
                        "required":["first","annual_rate_bps","payment","payment_day","paying_account_id"],
                        "properties":{
                            "first":{"type":"string","minLength":1},
                            "annual_rate_bps":{"type":"integer"},
                            "payment":{"type":"string","minLength":1},
                            "payment_day":{"type":"integer"},
                            "paying_account_id":{"type":"string","minLength":1}
                        }
                    }
                }
            }"#,
            Idempotency::Idempotent,
            CHECK,
            actions::set,
        ),
        CommandDefinition::plain(
            "transaction.pay_loan",
            "transaction",
            r#"{
                "type":"object","additionalProperties":false,
                "required":["id","expected_rev","expected_owed","posted_on"],
                "properties":{
                    "id":{"type":"string","minLength":1},
                    "expected_rev":{"type":"integer","minimum":0},
                    "expected_owed":{"type":"string","minLength":1},
                    "posted_on":{"type":"string","minLength":10,"maxLength":10},
                    "extra":{"type":"string","minLength":1}
                }
            }"#,
            Idempotency::Once,
            CHECK,
            actions::pay,
        ),
        CommandDefinition::plain(
            "transaction.import_loan_payment",
            "transaction",
            r#"{
                "type":"object","additionalProperties":false,
                "required":["id","expected_rev","month","outflow_id","inflow_id","interest_id"],
                "properties":{
                    "id":{"type":"string","minLength":1},
                    "expected_rev":{"type":"integer","minimum":0},
                    "month":{"type":"string","minLength":7,"maxLength":7},
                    "outflow_id":{"type":"string","minLength":1},
                    "inflow_id":{"type":"string","minLength":1},
                    "interest_id":{"type":"string","minLength":1}
                }
            }"#,
            Idempotency::Once,
            CHECK,
            actions::import,
        ),
        CommandDefinition::plain(
            "transaction.undo_loan_payment",
            "transaction",
            r#"{
                "type":"object","additionalProperties":false,
                "required":["id","expected_rev","month","outflow_id"],
                "properties":{
                    "id":{"type":"string","minLength":1},
                    "expected_rev":{"type":"integer","minimum":0},
                    "month":{"type":"string","minLength":7,"maxLength":7},
                    "outflow_id":{"type":"string","minLength":1}
                }
            }"#,
            Idempotency::Idempotent,
            CHECK,
            actions::undo,
        ),
    ]
}
