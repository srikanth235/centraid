use centraid_assist::ast::{DoValue, Statement};
use centraid_assist::gbnf::compile_gbnf;
use centraid_assist::lex::LexedTurn;
use centraid_assist::manifest::{ActionCard, CatalogManifest, FieldCard, FieldType, PROTOCOL_HASH};
use centraid_assist::parse::{parse_statement, validate_statement};
use centraid_assist::prompt::{PromptContext, render_dynamic_prompt};
use centraid_assist::schema::AssistSchema;

#[test]
fn runtime_added_and_mutated_action_cards_pass_prompt_gbnf_and_validation_without_protocol_change()
{
    let base_catalog = CatalogManifest::compiled();
    let base_hash = base_catalog.compute_catalog_hash();
    assert_eq!(base_hash, base_catalog.catalog_hash);
    let base_proto = base_catalog.protocol_hash.clone();

    let extra = ActionCard {
        op: "vehicle.log_service".to_owned(),
        app: "garage".to_owned(),
        command: "vehicle.log_service".to_owned(),
        gloss: "log vehicle maintenance oil change tire rotation".to_owned(),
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
                    "oil_change".to_owned(),
                    "tire_rotation".to_owned(),
                    "inspection".to_owned(),
                ]),
                required: true,
                cue: Some("oil_change(oil,lube)|tire_rotation(tires)|inspection(smog)".to_owned()),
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

    let mut mutated = base_catalog;
    mutated.actions.push(extra.clone());

    assert_ne!(base_hash, mutated.compute_catalog_hash());
    assert_eq!(base_proto, PROTOCOL_HASH);
    assert_eq!(mutated.protocol_hash, PROTOCOL_HASH);

    let user_text = "Log an oil change for Honda Civic today for $85.00 at 45000 miles";
    let lexed = LexedTurn::extract(user_text, &[], None);
    let extras = vec![extra.clone()];
    let ctx = PromptContext {
        today_line: "2026-12-01 (Tuesday)",
        prev_stmt: None,
        focus: None,
        pending: None,
        undo: None,
        extra_actions: &extras,
        matches: &[],
        ocr_lines: &[],
        user_text,
        image: false,
        ..PromptContext::default()
    };

    let prompt = render_dynamic_prompt(&ctx);
    assert!(
        prompt.contains("EXTRA_ACTIONS:") && prompt.contains("vehicle.log_service("),
        "new runtime action must surface in EXTRA_ACTIONS delta: {prompt}"
    );

    let schema = AssistSchema::compiled().with_extra_actions(&extras);
    let gbnf = compile_gbnf(AssistSchema::compiled(), &lexed, &extras, None, &[]);
    assert!(gbnf.contains("vehicle.log_service("), "{gbnf}");
    assert!(gbnf.contains("\"oil_change\""), "{gbnf}");

    let complete = parse_statement(
        "do(vehicle.log_service(vehicle_id=ref('Honda Civic'), service=oil_change, cost='85.00', mileage=45000, date=at('today')))",
    )
    .expect("parse complete");
    validate_statement(&complete, &schema).expect("validate complete with runtime action");

    let Statement::Do(steps) = complete else {
        panic!("expected do");
    };
    assert_eq!(steps[0].op, "vehicle.log_service");
    assert!(matches!(
        steps[0].args.iter().find(|(k, _)| k == "mileage").map(|(_, v)| v),
        Some(DoValue::Number(n)) if n == "45000"
    ));

    let bad_enum = parse_statement(
        "do(vehicle.log_service(vehicle_id=ref('Honda Civic'), service=bogus_service))",
    )
    .expect("parses syntactically");
    assert!(validate_statement(&bad_enum, &schema).is_err());
}

#[test]
fn chat_offers_reminders_without_the_editors_capture_payload() {
    let catalog = CatalogManifest::compiled();
    let task = catalog
        .actions
        .iter()
        .find(|a| a.command == "task.add")
        .expect("add a reminder");
    assert!(task.fields.iter().any(|f| f.name == "title"));
    assert!(!task.fields.iter().any(|f| f.name == "capture"));
    for action in &catalog.actions {
        for decl in centraid_domain::ACTIONS
            .iter()
            .filter(|a| a.command == action.command)
        {
            for field in decl.input.iter().filter(|f| f.screen) {
                assert!(
                    !action.fields.iter().any(|f| f.name == field.name),
                    "{}.{}",
                    action.op,
                    field.name
                );
            }
        }
    }
}
