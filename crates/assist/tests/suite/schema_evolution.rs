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

    assert!(
        grounded
            .candidate_ops
            .contains(&"vehicle.log_service".to_owned()),
        "new runtime action must surface in Top-10: {:?}",
        grounded.candidate_ops
    );

    let gbnf = compile_provenance_gbnf_with_state(&grounded, &mutated, &state);
    assert!(gbnf.contains("vehicle.log_service("));
    assert!(gbnf.contains("money-handle ::= \"@m1\""));
    assert!(gbnf.contains("number-handle ::= \"@n1\""));
    assert!(gbnf.contains("date-handle ::= \"@d1\""));
    assert!(gbnf.contains("\"oil_change\""));

    let complete = parse_ir(
        "act [vehicle.log_service(vehicle_id=@e1, service=oil_change, cost=@m1, mileage=@n1, date=@d1)]",
    )
    .expect("parse complete");
    AstGuard::check(&complete.ir).expect("ast guard ok");
    let IntentIr::Act(calls) = complete.ir else {
        panic!("expected act");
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

    // Partial call missing required `service` emits Draft with enum quick-tap chips.
    let partial = parse_ir("act [vehicle.log_service(vehicle_id=@e1, cost=@m1)]").expect("partial");
    let IntentIr::Act(p_calls) = partial.ir else {
        panic!("expected act");
    };
    let draft = resolve_partial_ir(&p_calls, &grounded, &state, &mutated);
    let ResolvedWrite::Draft { draft, chips, .. } = draft else {
        panic!("expected draft");
    };
    assert_eq!(draft.missing_slots, vec!["0:service"]);
    assert_eq!(chips.len(), 3);

    // AstGuard still blocks duplicate numeric handle reuse on runtime-added actions.
    let dup = parse_ir("act [vehicle.log_service(cost=@n1, mileage=@n1)]").expect("dup");
    assert!(matches!(
        AstGuard::check(&dup.ir),
        Err(AstGuardError::DuplicateNumericHandle { .. })
    ));
}
