use centraid_assist::grammar::compile_provenance_gbnf_with_state;
use centraid_assist::ground::{CeixHit, PreGrounder};
use centraid_assist::ir::{
    AstGuard, AstGuardError, IntentIr, ResolvedWrite, SlotValue, parse_ir, resolve_partial_ir,
};
use centraid_assist::manifest::{ActionCard, CatalogManifest, FieldCard, FieldType, PROTOCOL_HASH};
use centraid_assist::state::SessionState;

#[test]
fn runtime_added_and_mutated_action_cards_pass_retrieval_gbnf_and_resolution_without_protocol_change()
 {
    let base_catalog = CatalogManifest::compiled();
    let base_hash = base_catalog.compute_catalog_hash();
    assert_eq!(base_hash, base_catalog.catalog_hash);
    let base_proto = base_catalog.protocol_hash.clone();

    let mut mutated = base_catalog;
    mutated.actions.push(ActionCard {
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
    });

    assert_ne!(base_hash, mutated.compute_catalog_hash());
    assert_eq!(base_proto, PROTOCOL_HASH);
    assert_eq!(mutated.protocol_hash, PROTOCOL_HASH);

    let state = SessionState::default();
    let hits = vec![CeixHit {
        kind: "vehicle".to_owned(),
        entity_id: "veh_civic".to_owned(),
        title: "Honda Civic".to_owned(),
        exact: true,
    }];
    let grounded = PreGrounder::new().ground_with_catalog(
        "Log an oil change for Honda Civic today for $85.00 at 45000 miles",
        &[],
        &state,
        &mutated,
        &hits,
        None,
        "UTC",
        Some("2026-12-01T10:00"),
    );

    let prompt = grounded.render_for_input(&state, &mutated, false);
    assert!(
        prompt.contains("EXTRA_TOOLS:") && prompt.contains("vehicle.log_service("),
        "new runtime action must surface in EXTRA_TOOLS delta: {prompt}"
    );

    let gbnf = compile_provenance_gbnf_with_state(&grounded, &mutated, &state);
    assert!(gbnf.contains("vehicle.log_service("));
    assert!(gbnf.contains("money-handle ::= \"@m1\""));
    assert!(gbnf.contains("number-handle ::= \"@n1\""));
    assert!(gbnf.contains("date-handle ::= \"@d1\""));
    assert!(gbnf.contains("\"oil_change\""));

    let complete = parse_ir(
        "do(vehicle.log_service(vehicle_id=@e1, service=oil_change, cost=@m1, mileage=@n1, date=@d1))",
    )
    .expect("parse complete");
    AstGuard::check(&complete.ir).expect("ast guard ok");
    let IntentIr::Do(calls) = complete.ir else {
        panic!("expected do");
    };
    let resolved = resolve_partial_ir(&calls, &grounded, &state, &mutated);
    let ResolvedWrite::Complete {
        calls: resolved_calls,
    } = resolved
    else {
        panic!("expected complete write");
    };
    assert_eq!(
        resolved_calls[0].slots.get("cost"),
        Some(&SlotValue::Text("85.00 USD".to_owned()))
    );
    assert_eq!(
        resolved_calls[0].slots.get("mileage"),
        Some(&SlotValue::Text("45000 miles".to_owned()))
    );
    assert_eq!(
        resolved_calls[0].slots.get("date"),
        Some(&SlotValue::Text("2026-12-01".to_owned()))
    );

    let partial = parse_ir("do(vehicle.log_service(vehicle_id=@e1, cost=@m1))").expect("partial");
    let IntentIr::Do(p_calls) = partial.ir else {
        panic!("expected do");
    };
    let incomplete = resolve_partial_ir(&p_calls, &grounded, &state, &mutated);
    let ResolvedWrite::Incomplete {
        proposal, chips, ..
    } = incomplete
    else {
        panic!("expected incomplete proposal");
    };
    assert!(!proposal.ready);
    assert_eq!(proposal.missing_slots, vec!["0:service"]);
    assert_eq!(chips.len(), 3);

    let dup = parse_ir("do(vehicle.log_service(cost=@n1, mileage=@n1))").expect("dup");
    assert!(matches!(
        AstGuard::check(&dup.ir),
        Err(AstGuardError::DuplicateNumericHandle { .. })
    ));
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
