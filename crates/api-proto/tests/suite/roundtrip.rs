//! Every message round-trips, and the two distinctions that cost v0 incidents
//! survive the encoder (#1020, D-1020-C3).
//!
//! A round-trip test over generated code looks like testing prost, and it is
//! not: what is under test is the *schema*. `optional` on a scalar and a
//! present-but-empty message are the two ways proto3 can express "absent versus
//! empty", and choosing the wrong one is a silent loss that no compiler
//! catches. So the tests below assert the shapes the census names as seams —
//! absent column versus SQL NULL (seam 2), the delta prior image (seam 3) — and
//! not that `prost::Message` works.

use centraid_api_proto::core_v1::{
    self as core, Envelope, Error, RecordKey, Value, envelope, value,
};
use prost::Message;

fn text(literal: &str) -> Value {
    Value {
        kind: Some(value::Kind::Text(literal.to_owned())),
    }
}

fn integer(number: i64) -> Value {
    Value {
        kind: Some(value::Kind::Integer(number)),
    }
}

fn roundtrip<M: Message + Default + PartialEq + std::fmt::Debug>(message: &M) {
    let bytes = message.encode_to_vec();
    let decoded = M::decode(bytes.as_slice()).expect("decode what we just encoded");
    assert_eq!(&decoded, message);
}

#[test]
fn an_empty_editable_value_and_a_refused_draft_stay_distinct_from_links() {
    let title = core::RoomInlineText {
        field: Some(core::RoomField {
            selector_id: "field/inline/title/4".into(),
            label: "Title".into(),
            input: Some(core::room_field::Input::Text(core::RoomText {
                value: "Lunch".into(),
                accepted_seq: 1,
                ..Default::default()
            })),
            ..Default::default()
        }),
        finish_selector_id: "inline/finish/title/4".into(),
        ..Default::default()
    };
    let mut words = core::RoomInlineText {
        field: Some(core::RoomField {
            selector_id: "field/inline/notes/4".into(),
            hint: "Add notes".into(),
            input: Some(core::room_field::Input::Text(core::RoomText::default())),
            ..Default::default()
        }),
        finish_selector_id: "inline/finish/notes/4".into(),
        autosave_selector_id: "inline/autosave/notes/4".into(),
        autosave: Some(core::RoomAutosave::default()),
    };
    roundtrip(&core::RoomFact {
        label: "Add notes".into(),
        edit: Some(words.clone()),
        ..Default::default()
    });
    words.autosave = Some(core::RoomAutosave {
        phase: core::RoomAutosavePhase::Refused.into(),
        refused: true,
        reload_label: "Try again".into(),
        reload_selector_id: "inline/retry/notes/4".into(),
        ..Default::default()
    });
    words.field.as_mut().unwrap().input = Some(core::room_field::Input::Text(core::RoomText {
        value: "Meet at 1".into(),
        ..Default::default()
    }));
    roundtrip(&core::RoomHero {
        title_edit: Some(Box::new(title)),
        body_edit: Some(Box::new(words)),
        ..Default::default()
    });
}

#[test]
fn a_fact_without_a_picker_differs_from_an_empty_date_and_an_explicit_clear() {
    let plain = core::RoomFact {
        label: "Due".into(),
        value: "None".into(),
        open_selector_id: "fact/due/5".into(),
        ..Default::default()
    };
    roundtrip(&plain);
    let picker = core::RoomFact {
        moment: Some(core::RoomMoment::default()),
        ..plain.clone()
    };
    roundtrip(&picker);
    assert_ne!(plain.encode_to_vec(), picker.encode_to_vec());
    roundtrip(&core::RoomChange {
        selector_id: picker.open_selector_id,
        seq: 1,
        value: Some(core::room_change::Value::Moment(String::new())),
    });
}

/// An i64 beyond ±2^53−1 needs no escape. v0 had to send it as
/// `{i: "<decimal>"}` because JSON numbers are doubles, and census seam 2 is
/// the warning that a Rust port must not emit that escape for every integer.
#[test]
fn a_wide_integer_survives_without_a_decimal_text_escape() {
    for number in [
        0,
        1,
        -1,
        9_007_199_254_740_991, // Number.MAX_SAFE_INTEGER
        9_007_199_254_740_993, // the first integer JSON cannot hold
        i64::MAX,
        i64::MIN,
    ] {
        let decoded =
            Value::decode(integer(number).encode_to_vec().as_slice()).expect("decode integer");
        assert_eq!(decoded, integer(number));
    }
}

// TWO TESTS STOOD HERE AND THEIR MESSAGES ARE DELETED (#1029 §1).
//
// `the_prior_delta_keeps_absent_empty_and_populated_apart` pinned census seam
// 3 on a `LogRow`: absent `prior` means "no prior is known" and forces a
// re-bootstrap, a PRESENT EMPTY `PriorDelta` means "the statement touched only
// the key". `a_conflict_whose_row_is_gone_still_says_so_after_encoding` pinned
// `Conflict.actual_version == 0` as "the row is gone", a sentinel a SEAT read
// off a refused intent. `log.proto` and `intent.proto` are deleted with the
// replica log plane and the intent plane, so neither message exists.

/// Request id zero is the handshake and nothing else; every other body carries
/// a non-zero id. The envelope round-trips each body variant, which is the
/// cheapest statement that the oneof tags do not collide.
#[test]
fn every_envelope_body_round_trips() {
    let bodies = [
        envelope::Body::Request(core::Request {
            kind: Some(core::request::Kind::Hello(core::Hello {
                identity: None,
                schema_version: 1,
                min_supported: 1,
                product_version: "1.0.0-alpha.0".to_owned(),
                capabilities: vec!["replica".to_owned()],
            })),
        }),
        envelope::Body::Response(core::Response {
            kind: Some(core::response::Kind::Act(Box::new(core::ActResponse {
                status: core::ActStatus::Executed as i32,
                ..core::ActResponse::default()
            }))),
        }),
        envelope::Body::Event(core::Event {
            kind: Some(core::event::Kind::Change(core::ChangeEvent {
                table: "core_transaction".to_owned(),
                pk_set: vec![RecordKey {
                    values: vec![text("exp_1")],
                }],
            })),
        }),
        envelope::Body::Cancel(core::Cancel {}),
        envelope::Body::Error(Error {
            code: core::ErrorCode::Unauthorized as i32,
            detail: "not enrolled".to_owned(),
            diagnostic_id: String::new(),
            sentence: "This device is not enrolled on that vault.".to_owned(),
            moved: None,
        }),
        // THE REFUSAL THAT CARRIES A COMPANION (#1029 W5). `VAULT_MOVED` is
        // the one code with a message riding beside it, and a round trip that
        // only ever encoded the companion-less shape would not notice a field
        // number collision on the day a second companion is added.
        envelope::Body::Error(Error {
            code: core::ErrorCode::VaultMoved as i32,
            detail: "gateway: vault moved".to_owned(),
            diagnostic_id: String::new(),
            sentence: "This vault moved to your other phone.".to_owned(),
            moved: Some(core::VaultMoved {
                current_epoch: 7,
                moved_at_ms: 1_773_500_000_000,
            }),
        }),
    ];
    for (index, body) in bodies.into_iter().enumerate() {
        let envelope = Envelope {
            request_id: index as u64 + 1,
            body: Some(body),
        };
        roundtrip(&envelope);
    }
}

/// An act's output is OPAQUE BYTES, and that is
/// load-bearing: it is mechanism 2 of D-1020-C13, the reason a newer peer's
/// payload arrives whole even though prost drops unknown FIELDS.
///
/// It used to drive `Intent.input` and then the raw command's input; both
/// requests are deleted (#1029 §1, #1135) and `ActResponse.output` carries the
/// same claim for the write that survived.
#[test]
fn opaque_payloads_survive_byte_for_byte() {
    let payload: Vec<u8> = (0u8..=255).collect();
    let acted = core::ActResponse {
        status: core::ActStatus::Executed as i32,
        output: payload.clone(),
        ..core::ActResponse::default()
    };
    let decoded = core::ActResponse::decode(acted.encode_to_vec().as_slice()).expect("decode");
    assert_eq!(decoded.output, payload);
}

/// prost 0.14 has no unknown-field retention, and this test is what says so out
/// loud rather than leaving it to a comment (D-1020-C13). The red it would turn
/// if prost ever gained the feature is a welcome one: it means mechanism 1 can
/// be relaxed, and the decision gets re-made with evidence.
#[test]
fn prost_drops_unknown_fields_which_is_why_nothing_relays_a_decoded_message() {
    // A `Hello` plus field 99, varint 7 — a field no version of this schema
    // has. Tag byte for field 99, wire type 0 is `99 << 3 | 0 = 792`, encoded
    // as the varint [0x98, 0x06].
    let mut bytes = Envelope {
        request_id: 0,
        body: Some(envelope::Body::Request(core::Request {
            kind: Some(core::request::Kind::Hello(core::Hello {
                identity: None,
                schema_version: 2,
                min_supported: 1,
                product_version: "9.9.9".to_owned(),
                capabilities: Vec::new(),
            })),
        })),
    }
    .encode_to_vec();
    let original = bytes.len();
    bytes.extend_from_slice(&[0x98, 0x06, 0x07]);

    let decoded =
        Envelope::decode(bytes.as_slice()).expect("an unknown field must not fail decode");
    assert_eq!(
        decoded.request_id, 0,
        "the known fields still decode around the unknown one"
    );
    let reencoded = decoded.encode_to_vec();
    assert_eq!(
        reencoded.len(),
        original,
        "prost drops the unknown field on re-encode — if this assertion ever fails, prost gained \
         unknown-field retention and D-1020-C13's mechanism 1 can be revisited"
    );
}

// THE #1029 GATEWAY PROTOCOL'S ROUND TRIPS STOOD HERE — a commit's `prev_head`,
// a tombstone's `purge_after_ms`, a declaration with no plaintext-shaped field,
// the version and clock-skew refusals. Their messages left with that gateway's
// `gateway.proto`, `backup.proto` and `lease.proto` (#1080): the gateway a
// phone speaks to now declares its protocol in `crates/gateway/src/rules`, and
// its wire is held by that crate's own conformance suite.
