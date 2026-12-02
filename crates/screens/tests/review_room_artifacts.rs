//! Opt-in protobuf exporter for review screenshots. Every fixture comes from a real Core room
//! runtime response after registered vault commands; the test never constructs a Room tree.

use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_domain::apps::money as money_reads;
use centraid_domain::read::{Args, Reader};
use centraid_screens::room::snapshot;
use centraid_vault::clock::{FixedClock, SeededIds};
use prost::Message;
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_795_687_200_000;
const PERSON: &str = "01900000-0000-7000-8000-000000009101";
const PERSON_OTHER: &str = "01900000-0000-7000-8000-000000009110";
const PEOPLE_MATCH_EXISTING: &str = "01900000-0000-7000-8000-000000009116";
const ACCOUNT: &str = "01900000-0000-7000-8000-000000009102";
const OFX_ACCOUNT_A: &str = "01900000-0000-7000-8000-000000009114";
const OFX_ACCOUNT_B: &str = "01900000-0000-7000-8000-000000009115";
const TXN: &str = "01900000-0000-7000-8000-000000009103";
const TXN_SPLIT: &str = "01900000-0000-7000-8000-000000009113";
const BULK_TXN: &str = "01900000-0000-7000-8000-000000009111";
const SAVINGS: &str = "01900000-0000-7000-8000-000000009106";
const GROCERIES: &str = "01900000-0000-7000-8000-000000009107";
const DINING: &str = "01900000-0000-7000-8000-000000009108";
const HAND: &str = "01900000-0000-7000-8000-000000009109";
const RULE_EDIT: &str = "01900000-0000-7000-8000-000000009112";

fn phone(dir: &std::path::Path) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the vector parses")
        .seed();
    let handle = Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("review-room-artifacts")),
            ),
    )
    .expect("core opens");
    handle
        .open_own_bytes(dir.join("vault.bytes"))
        .expect("review vault content store opens");
    handle
        .with_vault(|vault| Ok(vault.found("Review household", "Alex Review")?))
        .expect("vault is founded");
    centraid_screens::attach(&handle);
    handle
}

fn command(handle: &Handle, name: &str, input: serde_json::Value, key: &str) {
    let outcome = handle
        .command(name, &input, key)
        .expect("registered command runs");
    assert_eq!(
        outcome.status,
        centraid_vault::CommandStatus::Executed,
        "{name}: {:?}",
        outcome.reason
    );
}

fn room(handle: &Handle, kind: wire::room_request::Kind) -> wire::RoomShown {
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(kind),
            })),
        })
        .expect("room request succeeds")
        .kind
        .expect("room response exists");
    let wire::response::Kind::Room(response) = answer else {
        panic!("expected room response");
    };
    response.shown.into_iter().last().expect("room is shown")
}

fn open(handle: &Handle, key: &str, tab: &str, root: bool) -> wire::RoomShown {
    room(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: key.to_owned(),
            tab: tab.to_owned(),
            root,
            ..Default::default()
        }),
    )
}

fn tap(handle: &Handle, shown: &wire::RoomShown, selector: &str) -> wire::RoomShown {
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::Send(wire::RoomSend {
                    instance: shown.instance,
                    event: Some(wire::RoomEvent {
                        kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                            selector_id: selector.to_owned(),
                        })),
                    }),
                })),
            })),
        })
        .expect("tap is processed")
        .kind
        .expect("tap response exists");
    let wire::response::Kind::Room(response) = answer else {
        panic!("expected room response");
    };
    response.shown.into_iter().last().expect("room is shown")
}

fn text_change(
    handle: &Handle,
    shown: &wire::RoomShown,
    selector: &str,
    seq: u64,
    value: &str,
) -> wire::RoomShown {
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::Send(wire::RoomSend {
                    instance: shown.instance,
                    event: Some(wire::RoomEvent {
                        kind: Some(wire::room_event::Kind::Change(wire::RoomChange {
                            selector_id: selector.to_owned(),
                            seq,
                            value: Some(wire::room_change::Value::Text(value.to_owned())),
                        })),
                    }),
                })),
            })),
        })
        .expect("field change is processed")
        .kind
        .expect("change response exists");
    let wire::response::Kind::Room(response) = answer else {
        panic!("expected room response");
    };
    response.shown.into_iter().last().expect("room is shown")
}

fn stage_bytes(handle: &Handle, bytes: &[u8], media_type: &str) -> wire::StageHandle {
    let frame = |kind| {
        let answer = handle
            .call(&wire::Request {
                kind: Some(wire::request::Kind::Stage(wire::StageRequest {
                    kind: Some(kind),
                })),
            })
            .expect("staging request succeeds")
            .kind
            .expect("staging response has a kind");
        let wire::response::Kind::Stage(response) = answer else {
            panic!("expected Stage response")
        };
        response.kind.expect("staging result exists")
    };
    let wire::stage_response::Kind::Begun(begun) =
        frame(wire::stage_request::Kind::Begin(wire::StageBegin {
            media_type: media_type.to_owned(),
            byte_size: bytes.len() as u64,
            source: wire::StageSource::Owned as i32,
            ..Default::default()
        }))
    else {
        panic!("staging did not begin")
    };
    let wire::stage_response::Kind::Chunked(_) =
        frame(wire::stage_request::Kind::Chunk(wire::StageChunk {
            staging_id: begun.staging_id.clone(),
            seq: 0,
            payload: bytes.to_vec(),
        }))
    else {
        panic!("staging did not accept bytes")
    };
    let wire::stage_response::Kind::Handle(staged) =
        frame(wire::stage_request::Kind::End(wire::StageEnd {
            staging_id: begun.staging_id,
        }))
    else {
        panic!("staging did not return a handle")
    };
    staged
}

fn pick_file(
    handle: &Handle,
    shown: &wire::RoomShown,
    selector: &str,
    name: &str,
    media_type: &str,
    staged: wire::StageHandle,
) -> wire::RoomShown {
    let requested = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::Send(wire::RoomSend {
                    instance: shown.instance,
                    event: Some(wire::RoomEvent {
                        kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                            selector_id: selector.to_owned(),
                        })),
                    }),
                })),
            })),
        })
        .expect("picker request succeeds")
        .kind
        .expect("room response exists");
    let wire::response::Kind::Room(requested) = requested else {
        panic!("expected room response")
    };
    let effect = requested
        .effects
        .iter()
        .find(|effect| matches!(effect.kind, Some(wire::shell_effect::Kind::PickFile(_))))
        .expect("file button asks the native picker");
    handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::Send(wire::RoomSend {
                    instance: shown.instance,
                    event: Some(wire::RoomEvent {
                        kind: Some(wire::room_event::Kind::EffectResult(
                            wire::ShellEffectResult {
                                effect_id: effect.effect_id,
                                outcome: Some(wire::shell_effect_result::Outcome::Picked(
                                    wire::ShellPicked {
                                        items: vec![wire::ShellPickedItem {
                                            name: name.to_owned(),
                                            media_type: media_type.to_owned(),
                                            size: staged.byte_size,
                                            stage_handle: Some(staged),
                                            ..Default::default()
                                        }],
                                    },
                                )),
                            },
                        )),
                    }),
                })),
            })),
        })
        .expect("picked file result succeeds")
        .kind
        .and_then(|answer| match answer {
            wire::response::Kind::Room(response) => response.shown.into_iter().last(),
            _ => None,
        })
        .expect("picked file returns the current room")
}

fn pick_photo(
    handle: &Handle,
    shown: &wire::RoomShown,
    selector: &str,
    name: &str,
    staged: wire::StageHandle,
) -> wire::RoomShown {
    let requested = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::Send(wire::RoomSend {
                    instance: shown.instance,
                    event: Some(wire::RoomEvent {
                        kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                            selector_id: selector.to_owned(),
                        })),
                    }),
                })),
            })),
        })
        .expect("photo picker request succeeds")
        .kind
        .expect("room response exists");
    let wire::response::Kind::Room(requested) = requested else {
        panic!("expected room response")
    };
    let effect = requested
        .effects
        .iter()
        .find(|effect| matches!(effect.kind, Some(wire::shell_effect::Kind::PickPhoto(_))))
        .expect("Attach photo asks the native picker");
    handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::Send(wire::RoomSend {
                    instance: shown.instance,
                    event: Some(wire::RoomEvent {
                        kind: Some(wire::room_event::Kind::EffectResult(
                            wire::ShellEffectResult {
                                effect_id: effect.effect_id,
                                outcome: Some(wire::shell_effect_result::Outcome::Picked(
                                    wire::ShellPicked {
                                        items: vec![wire::ShellPickedItem {
                                            name: name.to_owned(),
                                            media_type: "image/png".to_owned(),
                                            size: staged.byte_size,
                                            stage_handle: Some(staged),
                                            ..Default::default()
                                        }],
                                    },
                                )),
                            },
                        )),
                    }),
                })),
            })),
        })
        .expect("picked photo result succeeds")
        .kind
        .and_then(|answer| match answer {
            wire::response::Kind::Room(response) => response.shown.into_iter().last(),
            _ => None,
        })
        .expect("picked photo returns the current room")
}

fn option_change(
    handle: &Handle,
    shown: &wire::RoomShown,
    selector: &str,
    seq: u64,
    value: &str,
) -> wire::RoomShown {
    let previous_key = shown
        .room
        .as_ref()
        .map_or("<none>", |room| room.key.as_str());
    let previous_room = shown
        .room
        .as_ref()
        .map(snapshot::render)
        .unwrap_or_default();
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::Send(wire::RoomSend {
                    instance: shown.instance,
                    event: Some(wire::RoomEvent {
                        kind: Some(wire::room_event::Kind::Change(wire::RoomChange {
                            selector_id: selector.to_owned(),
                            seq,
                            value: Some(wire::room_change::Value::Option(value.to_owned())),
                        })),
                    }),
                })),
            })),
        })
        .expect("option change is processed")
        .kind
        .expect("change response exists");
    let wire::response::Kind::Room(response) = answer else {
        panic!("expected room response");
    };
    let response_debug = format!("{response:#?}");
    response.shown.into_iter().last().unwrap_or_else(|| {
        panic!(
            "option change selector {selector:?} seq {seq} returned no RoomShown from instance {} ({previous_key}): {response_debug}; previous room:\n{previous_room}",
            shown.instance
        )
    })
}

fn stage_fixture(
    destination: &std::path::Path,
    filename: &str,
    shown: &wire::RoomShown,
    screen_key: &str,
    scenario: &str,
    source_test: &str,
    fixtures: &mut Vec<serde_json::Value>,
) {
    let room = shown.room.as_ref().expect("real Room runtime response");
    assert_eq!(room.key, screen_key, "fixture belongs to requested room");
    std::fs::write(destination.join(filename), room.encode_to_vec()).expect("write Room protobuf");
    fixtures.push(json!({
        "file": filename,
        "screen_key": screen_key,
        "scenario": scenario,
        "source_test": source_test,
        "origin": "real Core registered commands + Room runtime",
        "native_owner_or_save_effect_performed": false
    }));
}

#[test]
#[ignore = "writes review protobufs and screenshot fixtures under mobile/androidApp/build/review/rooms"]
fn emit_review_room_artifacts_when_opted_in() {
    assert!(std::env::var("CENTRAID_REVIEW_CAPTURE").is_ok_and(|value| value == "1"));

    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../mobile/androidApp/build/review/rooms");
    std::fs::create_dir_all(&root).expect("artifact directory exists");
    let mut fixtures = Vec::new();

    let people_dir = tempfile::tempdir().expect("people vault directory");
    let people = phone(people_dir.path());
    command(
        &people,
        "person.add",
        json!({"id": PERSON, "title": "Alex Morgan", "role": "Architect", "org": "North Studio", "nickname": "Alex"}),
        "review-person",
    );
    command(
        &people,
        "person.save_contact_point",
        json!({"id": PERSON, "kind": "email", "value": "alex@example.test", "label": "Work", "preferred": true}),
        "review-person-email",
    );
    let people_root = open(&people, "people", "home", true);
    stage_fixture(
        &root,
        "people_root.pb",
        &people_root,
        "people",
        "People root after registering a person with a work email",
        "review_room_artifacts::emit_review_room_artifacts_when_opted_in",
        &mut fixtures,
    );

    let people_detail = open(&people, &format!("person/{PERSON}"), "home", false);
    stage_fixture(
        &root,
        "people_detail.pb",
        &people_detail,
        &format!("person/{PERSON}"),
        "Person detail with persisted role, organization, and contact point",
        "review_room_artifacts::emit_review_room_artifacts_when_opted_in",
        &mut fixtures,
    );

    let people_edit = open(&people, &format!("person/{PERSON}/edit"), "home", false);
    stage_fixture(
        &root,
        "people_edit_form.pb",
        &people_edit,
        &format!("person/{PERSON}/edit"),
        "Person editor populated from registered person and contact-point commands",
        "room_people::new_and_edit_person_forms_keep_and_clear_d1_drafts",
        &mut fixtures,
    );

    command(
        &people,
        "person.add",
        json!({"id": PERSON_OTHER, "title": "Jordan Lee", "role": "Designer"}),
        "review-person-other",
    );
    command(
        &people,
        "entity.retitle",
        json!({"id": PERSON, "title": "Alex Morgan, updated"}),
        "review-person-retitle",
    );
    let versions = open(&people, &format!("person/{PERSON}/versions"), "home", false);
    stage_fixture(
        &root,
        "people_versions.pb",
        &versions,
        &format!("person/{PERSON}/versions"),
        "Earlier person revisions after a registered retitle command",
        "room_people::person_detail_shows_timeline_footers_catch_up_and_date_reminder_toggle",
        &mut fixtures,
    );

    let link_picker = open(&people, &format!("person/{PERSON}/link"), "home", false);
    stage_fixture(
        &root,
        "people_link_picker.pb",
        &link_picker,
        &format!("person/{PERSON}/link"),
        "Link picker with another registered person available; no link has been committed",
        "room_link_picker::link_picker_adds_a_search_result_and_undoes_the_link",
        &mut fixtures,
    );

    // Earlier detail sheets were opened on this tab after the root snapshot;
    // reopen the actual list before tapping its selector.
    let people_root = open(&people, "people", "home", true);
    let selecting = tap(&people, &people_root, &format!("row/{PERSON}/menu/select"));
    stage_fixture(
        &root,
        "people_selection_mode.pb",
        &selecting,
        "people",
        "People list selection mode before a bulk action",
        "room_people::home_tile_opens_people_and_list_flows_work",
        &mut fixtures,
    );

    command(
        &people,
        "follow.contacts",
        json!({
            "origin": {"ref": "review-phone", "label": "Phone", "device_id": "review-device"},
            "complete": true,
            "records": [{"external_id": "review-phone-jordan", "device_id": "review-device", "fields": {"title": "Jordan Phone", "given": "Jordan", "family": "Lee"}}]
        }),
        "review-phone-first-pass",
    );
    let followed_people = open(&people, "people", "home", true);
    let followed_id = snapshot::render(followed_people.room.as_ref().expect("People room"))
        .lines()
        .find(|line| line.contains("Jordan Phone\""))
        .and_then(|line| line.split("#row/").nth(1))
        .and_then(|rest| rest.split_whitespace().next())
        .expect("registered follow creates a visible person row")
        .to_owned();
    command(
        &people,
        "entity.retitle",
        json!({"id": followed_id, "title": "Jordan Member Title"}),
        "review-member-title-correction",
    );
    command(
        &people,
        "follow.contacts",
        json!({
            "origin": {"ref": "review-phone", "label": "Phone", "device_id": "review-device"},
            "complete": true,
            "records": [{"external_id": "review-phone-jordan", "device_id": "review-device", "fields": {"title": "Jordan Phone Updated", "given": "Jordan", "family": "Lee"}}]
        }),
        "review-phone-second-pass",
    );
    let phone_says = open(&people, &format!("person/{followed_id}"), "home", false);
    let room = phone_says.room.as_ref().expect("Phone Says detail room");
    let ready = match room.state.as_ref().expect("detail state") {
        wire::room::State::Ready(ready) => ready,
        other => panic!("Phone Says detail should be ready: {other:?}"),
    };
    let says = ready
        .blocks
        .iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::Says(says)) => Some(says),
            _ => None,
        })
        .expect("a real phone title difference is rendered as RoomSays");
    assert_eq!(
        wire::RoomSaysSource::try_from(says.source),
        Ok(wire::RoomSaysSource::Phone)
    );
    assert!(
        says.fields.iter().any(|field| {
            field.label == "Name"
                && field.stated == "Jordan Phone Updated"
                && field.mine == "Jordan Member Title"
                && !field.take_selector_id.is_empty()
        }),
        "RoomSays must contain the phone title, member title, and scoped take selector: {says:?}"
    );
    stage_fixture(
        &root,
        "people_phone_says.pb",
        &phone_says,
        &format!("person/{followed_id}"),
        "Phone-stated title difference with a field-scoped take action",
        "vault/tests/lane_follow_people.rs::a_person_reports_title_scalars_and_points_while_they_differ_and_nothing_once_equal",
        &mut fixtures,
    );

    let match_dir = tempfile::tempdir().expect("shared-phone match vault directory");
    let match_people = phone(match_dir.path());
    command(
        &match_people,
        "person.add",
        json!({"id": PEOPLE_MATCH_EXISTING, "title": "Bob Smith"}),
        "review-shared-phone-bob",
    );
    command(
        &match_people,
        "person.save_contact_point",
        json!({"id": PEOPLE_MATCH_EXISTING, "kind": "phone", "value": "555 0199"}),
        "review-shared-phone-bob-phone",
    );
    let match_root = open(&match_people, "people", "home", true);
    let imported_contact = b"BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Anna Smith\r\nORG:North Studio\r\nTEL:555-0199\r\nEMAIL:anna@example.com\r\nEND:VCARD\r\n";
    let match_preview = pick_file(
        &match_people,
        &match_root,
        "more/import",
        "contacts.vcf",
        "text/vcard",
        stage_bytes(&match_people, imported_contact, "text/vcard"),
    );
    let match_text = snapshot::render(match_preview.room.as_ref().expect("match preview room"));
    assert!(
        match_text.contains("Anna Smith → Bob Smith"),
        "shared-phone review names both people before any merge: {match_text}"
    );
    stage_fixture(
        &root,
        "people_shared_phone_match_preview.pb",
        &match_preview,
        "people",
        "Real staged vCard import review naming the existing Bob Smith match for Anna Smith; no import confirmation has been accepted",
        "room_people_shared_phone_proposal::shared_phone_match_is_named_in_preview_cancelled_without_writes_then_confirmed",
        &mut fixtures,
    );

    let money_dir = tempfile::tempdir().expect("money vault directory");
    let money = phone(money_dir.path());
    command(
        &money,
        "account.add",
        json!({"id": ACCOUNT, "title": "Everyday checking", "type": "checking", "currency": "USD", "opening_minor": 125000, "opening_on": "2026-01-01"}),
        "review-account",
    );
    command(
        &money,
        "account.add",
        json!({"id": SAVINGS, "title": "Savings", "type": "savings", "currency": "USD", "opening_minor": 50000, "opening_on": "2026-01-01"}),
        "review-savings",
    );
    for (id, title, external_ref) in [
        (OFX_ACCOUNT_A, "OFX checking A", "BANK-1144"),
        (OFX_ACCOUNT_B, "OFX checking B", "BANK-1155"),
    ] {
        command(
            &money,
            "account.add",
            json!({"id": id, "title": title, "type": "checking", "currency": "USD", "external_ref": external_ref}),
            &format!("review-{id}"),
        );
    }
    command(
        &money,
        "txn.add",
        json!({"id": TXN, "account_id": ACCOUNT, "posted_on": "2026-11-24", "amount_minor": -8450, "title": "Market Fresh", "memo": "Weekly produce"}),
        "review-transaction",
    );
    command(
        &money,
        "txn.add",
        json!({"id": BULK_TXN, "account_id": ACCOUNT, "posted_on": "2026-11-22", "amount_minor": -2400, "title": "Pharmacy"}),
        "review-bulk-transaction",
    );
    command(
        &money,
        "category.add",
        json!({"id": GROCERIES, "title": "Groceries"}),
        "review-groceries",
    );
    command(
        &money,
        "category.add",
        json!({"id": DINING, "title": "Dining"}),
        "review-dining",
    );
    command(
        &money,
        "txn.add",
        json!({
            "id": TXN_SPLIT,
            "account_id": ACCOUNT,
            "posted_on": "2026-11-23",
            "amount_minor": -6400,
            "title": "Dinner with friends",
            "splits": [
                {"category_id": GROCERIES, "amount_minor": -4000, "memo": "Market"},
                {"category_id": DINING, "amount_minor": -2400, "memo": "Cafe"}
            ]
        }),
        "review-split-transaction",
    );
    command(
        &money,
        "rule.add",
        json!({
            "id": RULE_EDIT,
            "match": "contains",
            "text": "MKT FRESH",
            "display_name": "Market Fresh",
            "category_id": GROCERIES,
            "position": 2.5
        }),
        "review-rule-edit",
    );
    let category_list = open(&money, "money/categories", "money", true);
    let category_edit = tap(&money, &category_list, &format!("cat/{GROCERIES}/edit"));
    let category_edit_text =
        snapshot::render(category_edit.room.as_ref().expect("category editor"));
    assert!(
        category_edit_text.contains("Edit category"),
        "{category_edit_text}"
    );
    assert!(
        category_edit_text.contains("Groceries"),
        "{category_edit_text}"
    );
    stage_fixture(
        &root,
        "money_category_edit.pb",
        &category_edit,
        &format!("money/category/{GROCERIES}/edit"),
        "Existing category editor opened from the category row menu",
        "room_money::category_editor_refuses_a_stale_title_and_undoes_a_fresh_rename",
        &mut fixtures,
    );
    let rules = open(&money, "money/rules", "money", true);
    let rule_edit = tap(&money, &rules, &format!("rule/{RULE_EDIT}/edit"));
    let rule_edit_text = snapshot::render(rule_edit.room.as_ref().expect("rule editor"));
    assert!(rule_edit_text.contains("Edit rule"), "{rule_edit_text}");
    assert!(rule_edit_text.contains("MKT FRESH"), "{rule_edit_text}");
    assert!(rule_edit_text.contains("2.5"), "{rule_edit_text}");
    stage_fixture(
        &root,
        "money_rule_edit.pb",
        &rule_edit,
        &format!("money/rule/{RULE_EDIT}/edit"),
        "Rule editor with exact stored fractional order and member-visible matching fields",
        "room_money::rule_editor_refuses_stale_save_and_preserves_hidden_filters_on_edit_and_undo",
        &mut fixtures,
    );
    let split_detail = open(&money, &format!("money/txn/{TXN_SPLIT}"), "home", true);
    assert_eq!(
        split_detail.room.as_ref().expect("transaction detail").key,
        format!("money/txn/{TXN_SPLIT}")
    );
    let split_editor = open(
        &money,
        &format!("money/txn/{TXN_SPLIT}/edit"),
        "home",
        false,
    );
    let split_text = snapshot::render(split_editor.room.as_ref().expect("split editor"));
    assert!(split_text.contains("Groceries"), "{split_text}");
    assert!(split_text.contains("Dining"), "{split_text}");
    stage_fixture(
        &root,
        "money_split_edit.pb",
        &split_editor,
        &format!("money/txn/{TXN_SPLIT}/edit"),
        "Existing transaction form opened with both exact persisted split parts ready to edit",
        "room_money::transaction_split_editor_saves_exact_parts_and_one_undo_restores_them",
        &mut fixtures,
    );
    let split_remove_last = tap(&money, &split_editor, "split/1/remove");
    let split_remove_first = tap(&money, &split_remove_last, "split/0/remove");
    let split_cleared = tap(&money, &split_remove_first, "form/save");
    let cleared_splits = Reader::open(money.path())
        .expect("Money reader opens after split clear")
        .run(
            &money_reads::TXN_SPLITS,
            &Args::new().text("txn", TXN_SPLIT),
        )
        .expect("cleared split rows read")
        .rows;
    assert!(
        cleared_splits.is_empty(),
        "actual form removal and Save clear all persisted split rows"
    );
    let split_cleared_room = split_cleared
        .room
        .as_ref()
        .expect("cleared transaction detail");
    let clear_status = split_cleared_room
        .status_line
        .as_ref()
        .expect("clearing split parts offers an Undo");
    assert_eq!(clear_status.action_label, "Undo");
    let split_detail_key = format!("money/txn/{TXN_SPLIT}");
    stage_fixture(
        &root,
        "money_split_cleared.pb",
        &split_cleared,
        &split_detail_key,
        "Transaction detail after the member removed both split parts in the editor and saved; persisted split query is empty and the real Undo is available",
        "room_money::transaction_split_editor_clears_all_parts_and_one_undo_restores_them",
        &mut fixtures,
    );
    let split_restored = tap(&money, &split_cleared, &clear_status.action_selector_id);
    let restored_splits = Reader::open(money.path())
        .expect("Money reader opens after split Undo")
        .run(
            &money_reads::TXN_SPLITS,
            &Args::new().text("txn", TXN_SPLIT),
        )
        .expect("restored split rows read")
        .rows;
    assert_eq!(
        restored_splits.len(),
        2,
        "one Undo restores both split parts"
    );
    assert_eq!(restored_splits[0].category_id, GROCERIES);
    assert_eq!(restored_splits[0].amount_minor, -4000);
    assert_eq!(restored_splits[0].memo.as_deref(), Some("Market"));
    assert_eq!(restored_splits[1].category_id, DINING);
    assert_eq!(restored_splits[1].amount_minor, -2400);
    assert_eq!(restored_splits[1].memo.as_deref(), Some("Cafe"));
    stage_fixture(
        &root,
        "money_split_cleared_undo.pb",
        &split_restored,
        &split_detail_key,
        "Transaction detail after one Undo restored the exact original ordered split rows",
        "room_money::transaction_split_editor_clears_all_parts_and_one_undo_restores_them",
        &mut fixtures,
    );
    let ofx = br#"OFXHEADER:100
DATA:OFXSGML
VERSION:102
SECURITY:NONE
ENCODING:USASCII
CHARSET:1252
COMPRESSION:NONE
OLDFILEUID:NONE
NEWFILEUID:NONE

<OFX><BANKMSGSRSV1>
<STMTTRNRS><STMTRS><CURDEF>USD<BANKACCTFROM><BANKID>0001<ACCTID>BANK-1144</BANKACCTFROM><BANKTRANLIST><STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20261120<TRNAMT>-12.50<FITID>review-ofx-a<NAME>First statement</STMTTRN></BANKTRANLIST><LEDGERBAL><BALAMT>100.00<DTASOF>20261120</LEDGERBAL></STMTRS></STMTTRNRS>
<STMTTRNRS><STMTRS><CURDEF>USD<BANKACCTFROM><BANKID>0001<ACCTID>BANK-1155</BANKACCTFROM><BANKTRANLIST><STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20261121<TRNAMT>-23.75<FITID>review-ofx-b<NAME>Second statement</STMTTRN></BANKTRANLIST><LEDGERBAL><BALAMT>200.00<DTASOF>20261121</LEDGERBAL></STMTRS></STMTTRNRS>
</BANKMSGSRSV1></OFX>"#;
    let import = open(&money, "money/import-csv", "home", true);
    let ofx_choice = pick_file(
        &money,
        &import,
        "csv/pick",
        "two-accounts.ofx",
        "application/x-ofx",
        stage_bytes(&money, ofx, "application/x-ofx"),
    );
    let ofx_text = snapshot::render(ofx_choice.room.as_ref().expect("OFX account choices"));
    assert!(ofx_text.contains("OFX checking A"), "{ofx_text}");
    assert!(ofx_text.contains("OFX checking B"), "{ofx_text}");
    assert!(ofx_text.contains("Choose an account"), "{ofx_text}");
    stage_fixture(
        &root,
        "money_ofx_account_choice.pb",
        &ofx_choice,
        "money/import-csv",
        "Real two-account OFX preview waiting for the member's account choice",
        "room_money::ofx_account_choice_imports_rows_and_checkpoint_with_one_undo",
        &mut fixtures,
    );
    let money_root = open(&money, "money", "home", true);
    stage_fixture(
        &root,
        "money_root.pb",
        &money_root,
        "money",
        "Money activity with a checking account and posted expense",
        "review_room_artifacts::emit_review_room_artifacts_when_opted_in",
        &mut fixtures,
    );
    let selecting = tap(&money, &money_root, &format!("row/{TXN}/menu/select"));
    let selecting = tap(&money, &selecting, &format!("row/{TXN}"));
    let selected = tap(&money, &selecting, &format!("row/{BULK_TXN}"));
    let selected_text = snapshot::render(selected.room.as_ref().expect("selection screen"));
    assert!(selected_text.contains("2 selected"), "{selected_text}");
    stage_fixture(
        &root,
        "money_selection_mode.pb",
        &selected,
        "money",
        "Two selected transactions before one bulk category action and one Undo",
        "room_money::home_tile_opens_money_activity_and_list_flows_work",
        &mut fixtures,
    );

    let csv = open(&money, "money/import-csv", "home", true);
    let staged = stage_bytes(
        &money,
        b"Date,Description,Amount\n2026-11-03,Transit,-3.25\n2026-11-01,Bakery,-12.50\n2026-11-02,Refund,5.00",
        "text/csv",
    );
    let csv = pick_file(
        &money,
        &csv,
        "csv/pick",
        "statement.csv",
        "text/csv",
        staged,
    );
    // The current importer detects these standard headers and presents its preview directly;
    // this screen no longer has the older date/description/amount mapping selectors.
    stage_fixture(
        &root,
        "money_import_preview.pb",
        &csv,
        "money/import-csv",
        "Auto-detected CSV preview from source rows supplied out of date order",
        "review_room_artifacts::emit_review_room_artifacts_when_opted_in",
        &mut fixtures,
    );

    let ambiguous_csv = open(&money, "money/import-csv", "home", true);
    let staged = stage_bytes(
        &money,
        b"Date,Description,Amount\n03/04/2026,Market,-18.25\n04/03/2026,Transit,-3.25",
        "text/csv",
    );
    let ambiguous_csv = pick_file(
        &money,
        &ambiguous_csv,
        "csv/pick",
        "statement.csv",
        "text/csv",
        staged,
    );
    let question = ambiguous_csv
        .room
        .as_ref()
        .expect("ambiguous CSV form is shown");
    let question_text = centraid_screens::room::snapshot::render(question);
    assert!(question_text.contains("03/04/2026 could mean March 4 or April 3"));
    assert!(!question_text.contains("section #section/preview"));
    stage_fixture(
        &root,
        "money_csv_date_order_question.pb",
        &ambiguous_csv,
        "money/import-csv",
        "Ambiguous slash dates pause import and ask the member to choose month/day or day/month",
        "room_money::ambiguous_slash_dates_are_not_importable_until_member_chooses_order",
        &mut fixtures,
    );
    let ambiguous_csv = option_change(&money, &ambiguous_csv, "csv/date_order", 1, "mdy");
    assert!(
        centraid_screens::room::snapshot::render(
            ambiguous_csv
                .room
                .as_ref()
                .expect("chosen preview is shown")
        )
        .contains("meta=\"4 Mar\"")
    );
    stage_fixture(
        &root,
        "money_ambiguous_csv_date_order.pb",
        &ambiguous_csv,
        "money/import-csv",
        "Slash dates that can be read as month/day or day/month, with the member's explicit month/day choice visible",
        "room_money::csv_import_maps_columns_previews_three_rows_and_imports",
        &mut fixtures,
    );

    let currency = open(
        &money,
        &format!("money/account/{SAVINGS}/currency"),
        "home",
        false,
    );
    let currency = text_change(&money, &currency, "field/currency", 1, "EUR");
    let currency_confirm = tap(&money, &currency, "form/save");
    let currency_key = currency_confirm
        .room
        .as_ref()
        .expect("currency confirmation room")
        .key
        .clone();
    stage_fixture(
        &root,
        "money_currency_correction.pb",
        &currency_confirm,
        &currency_key,
        "Currency change confirmation before committing account currency correction",
        "review_room_artifacts::emit_review_room_artifacts_when_opted_in",
        &mut fixtures,
    );

    command(
        &money,
        "txn.add",
        json!({"id": HAND, "account_id": ACCOUNT, "posted_on": "2026-11-26", "amount_minor": -4800, "title": "Monthly Utility"}),
        "review-hand-transaction",
    );
    command(
        &money,
        "follow.statement",
        json!({"origin": {"ref": ACCOUNT, "label": "Monthly utility statement", "fills": ACCOUNT}, "records": [
            {"external_id": "review:utility-sep", "fields": {"title": "Monthly Utility", "posted_on": "2026-09-30", "amount_minor": -4800}},
            {"external_id": "review:utility-oct", "fields": {"title": "Monthly Utility", "posted_on": "2026-10-30", "amount_minor": -4800}},
            {"external_id": "review:utility-nov", "fields": {"title": "Monthly Utility", "posted_on": "2026-11-26", "amount_minor": -4800}}
        ]}),
        "review-recurring-statements",
    );
    let recurring = open(&money, "money/recurring", "home", false);
    stage_fixture(
        &root,
        "money_recurring.pb",
        &recurring,
        "money/recurring",
        "Derived recurring observation summary from three imported monthly statements",
        "review_room_artifacts::emit_review_room_artifacts_when_opted_in",
        &mut fixtures,
    );
    let match_accounts = open(&money, "money/matches", "home", false);
    let match_hands = tap(&money, &match_accounts, &format!("account/{ACCOUNT}"));
    stage_fixture(
        &root,
        "money_match_proposals.pb",
        &match_hands,
        &format!("money/matches/account/{ACCOUNT}"),
        "Hand-entered transaction list with statement match proposals",
        "review_room_artifacts::emit_review_room_artifacts_when_opted_in",
        &mut fixtures,
    );
    let match_candidates = tap(&money, &match_hands, &format!("hand/{HAND}"));
    stage_fixture(
        &root,
        "money_match_candidates.pb",
        &match_candidates,
        &format!("money/matches/hand/{HAND}"),
        "Statement candidates shown for explicit review before any match commit",
        "review_room_artifacts::emit_review_room_artifacts_when_opted_in",
        &mut fixtures,
    );

    command(
        &money,
        "txn.add",
        json!({"id": "01900000-0000-7000-8000-000000009104", "account_id": ACCOUNT, "posted_on": "2026-11-10", "amount_minor": -50000, "title": "Transfer to Savings"}),
        "review-transfer-out",
    );
    command(
        &money,
        "txn.add",
        json!({"id": "01900000-0000-7000-8000-000000009105", "account_id": SAVINGS, "posted_on": "2026-11-10", "amount_minor": 50000, "title": "Transfer from Checking"}),
        "review-transfer-in",
    );
    command(
        &money,
        "txn.link_transfer",
        json!({"id": "01900000-0000-7000-8000-000000009104", "other_id": "01900000-0000-7000-8000-000000009105"}),
        "review-transfer-link",
    );
    let transfers = open(&money, "money/transfers", "home", true);
    stage_fixture(
        &root,
        "money_transfer.pb",
        &transfers,
        "money/transfers",
        "Transfer list after a registered linked transfer command",
        "review_room_artifacts::emit_review_room_artifacts_when_opted_in",
        &mut fixtures,
    );
    let money_detail = open(&money, &format!("money/txn/{TXN}"), "home", false);
    stage_fixture(
        &root,
        "money_detail.pb",
        &money_detail,
        &format!("money/txn/{TXN}"),
        "Transaction detail for a persisted checking expense",
        "review_room_artifacts::emit_review_room_artifacts_when_opted_in",
        &mut fixtures,
    );
    const RECEIPT_PNG: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f,
        0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x60,
        0x60, 0x60, 0xf8, 0x0f, 0x00, 0x01, 0x04, 0x01, 0x00, 0x5f, 0xe5, 0xc3, 0x4b, 0x00, 0x00,
        0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    let receipt_attached = pick_photo(
        &money,
        &money_detail,
        "attach/add/photo",
        "receipt.png",
        stage_bytes(&money, RECEIPT_PNG, "image/png"),
    );
    let receipt_text = snapshot::render(
        receipt_attached
            .room
            .as_ref()
            .expect("attached receipt detail"),
    );
    assert!(receipt_text.contains("receipt.png"), "{receipt_text}");
    stage_fixture(
        &root,
        "money_receipt_attached.pb",
        &receipt_attached,
        &format!("money/txn/{TXN}"),
        "Transaction detail after a real staged receipt attachment through the Room picker",
        "room_money::transaction_receipt_picker_stages_and_undoes_a_real_photo_attachment",
        &mut fixtures,
    );

    command(
        &money,
        "follow.statement",
        json!({
            "origin": {"ref": ACCOUNT, "label": "Checking statement", "fills": ACCOUNT},
            "records": [{
                "external_id": "review:statement-line",
                "fields": {
                    "title": "CORNER COOP #44",
                    "posted_on": "2026-11-19",
                    "amount_minor": -6200,
                    "line": {"memo": "Bank memo", "imported_from": "CSV"}
                }
            }]
        }),
        "review-statement-import",
    );
    let reimport = money
        .command(
            "follow.statement",
            &json!({
                "origin": {"ref": ACCOUNT, "label": "Checking statement", "fills": ACCOUNT},
                "records": [{
                    "external_id": "review:statement-line",
                    "fields": {
                        "title": "CORNER COOP #44",
                        "posted_on": "2026-11-19",
                        "amount_minor": -6200,
                        "line": {"memo": "Bank memo", "imported_from": "CSV"}
                    }
                }]
            }),
            "review-statement-reimport",
        )
        .expect("statement reimport runs with a new invoke key");
    assert_eq!(
        reimport.status,
        centraid_vault::CommandStatus::Executed,
        "statement reimport: {:?}",
        reimport.reason
    );
    assert_eq!(reimport.output["unchanged"].as_i64(), Some(1));
    let reimported_activity = open(&money, "money", "home", true);
    stage_fixture(
        &root,
        "money_statement_reimport_unchanged.pb",
        &reimported_activity,
        "money",
        "After a second statement import with a new invoke key reports one unchanged row and no duplicate transaction",
        "vault/tests/money.rs::a_statement_is_followed_line_by_line_and_a_reimport_writes_nothing",
        &mut fixtures,
    );
    let activity = open(&money, "money", "home", true);
    let statement_id = snapshot::render(activity.room.as_ref().expect("activity room"))
        .lines()
        .find(|line| line.contains("CORNER COOP #44"))
        .and_then(|line| line.split("#row/").nth(1))
        .and_then(|rest| rest.split_whitespace().next())
        .expect("statement line is visible in activity")
        .to_owned();
    command(
        &money,
        "entity.retitle",
        json!({"id": statement_id, "title": "Corner Co-op"}),
        "review-statement-retitle",
    );
    command(
        &money,
        "txn.edit",
        json!({"id": statement_id, "amount_minor": -6000, "posted_on": "2026-11-20"}),
        "review-statement-edit",
    );
    command(
        &money,
        "txn.split",
        json!({"id": statement_id, "parts": [
            {"category_id": GROCERIES, "amount_minor": -4000},
            {"category_id": DINING, "amount_minor": -2000}
        ]}),
        "review-statement-split",
    );
    let statement_detail = open(&money, &format!("money/txn/{statement_id}"), "home", false);
    let statement_text =
        snapshot::render(statement_detail.room.as_ref().expect("statement detail"));
    assert!(
        statement_text.contains("Groceries"),
        "split has a Groceries part: {statement_text}"
    );
    assert!(
        statement_text.contains("Dining"),
        "split has a Dining part: {statement_text}"
    );
    stage_fixture(
        &root,
        "money_statement_says.pb",
        &statement_detail,
        &format!("money/txn/{statement_id}"),
        "Edited statement entry showing both split parts and the retained values the statement originally supplied",
        "room_money::txn_detail_shows_splits_statement_says_and_footers",
        &mut fixtures,
    );

    // Layout-pressure input for Android's overlay/glass check. Keep this outside the owner-review
    // manifest so it does not alter the 20 promise and Money scenario fixtures above.
    let glass_dir = tempfile::tempdir().expect("glass fixture vault directory");
    let glass = phone(glass_dir.path());
    const GLASS_ACCOUNT: &str = "01900000-0000-7000-8000-000000009112";
    command(
        &glass,
        "account.add",
        json!({"id": GLASS_ACCOUNT, "title": "Scroll pressure", "type": "checking", "currency": "USD", "opening_minor": 125000, "opening_on": "2026-01-01"}),
        "glass-account",
    );
    for index in 1..=40_u32 {
        let id = format!("01900000-0000-7000-8000-{index:012}");
        let day = (index - 1) % 28 + 1;
        command(
            &glass,
            "txn.add",
            json!({
                "id": id,
                "account_id": GLASS_ACCOUNT,
                "posted_on": format!("2026-11-{day:02}"),
                "amount_minor": -i64::from(index) * 125,
                "title": format!("Glass row {index:02}")
            }),
            &format!("glass-row-{index:02}"),
        );
    }
    let glass_activity = open(&glass, "money", "home", true);
    let glass_room = glass_activity.room.as_ref().expect("glass Money room");
    assert_eq!(glass_room.key, "money");
    let glass_text = snapshot::render(glass_room);
    assert!(
        glass_text
            .lines()
            .filter(|line| line.trim_start().starts_with("row #row/"))
            .count()
            == 40,
        "layout fixture has 40 transaction rows to extend behind the footer: {glass_text}"
    );
    std::fs::write(
        root.join("money_glass_scroll.pb"),
        glass_room.encode_to_vec(),
    )
    .expect("layout fixture protobuf is written");
    std::fs::write(
        root.join("money_glass_scroll.json"),
        serde_json::to_vec_pretty(&json!({
            "file": "money_glass_scroll.pb",
            "screen_key": "money",
            "scenario": "40 registered Money transactions provide content beneath the overlaid footer for a layout-pressure check",
            "source_test": "review_room_artifacts::emit_review_room_artifacts_when_opted_in",
            "origin": "real Core registered commands + Room runtime",
            "owner_review_fixture": false
        }))
        .expect("layout fixture metadata encodes"),
    )
    .expect("layout fixture metadata is written");

    let manifest = json!({
        "schema_version": 1,
        "generated_by": "crates/screens/tests/review_room_artifacts.rs::emit_review_room_artifacts_when_opted_in",
        "artifact_format": "prost-encoded centraid.core.v1.Room",
        "native_os_owner_or_save_effects_simulated": false,
        "fixtures": fixtures,
        "coverage_notes": [
            "These artifacts prove Rust Room output only; they are not native-device approval.",
            "Owner authentication, OS save sheets, clipboard behavior, and hardware picker behavior are not simulated.",
            "This capture includes category and rule edit forms, populated and cleared split editors with restored-after-Undo detail, a two-account OFX choice, the unanswered ambiguous slash-date question with import blocked, the preview after explicit date order choice, CSV mapping, account currency confirmation, linked transfer, a second statement import reporting one unchanged row, and split statement-says detail.",
            "People captures cover root/detail, populated editor, version list, link picker, selection mode, a real registered Phone-stated title difference, and the named shared-phone import review. The link picker capture does not commit a link; the selection capture does not commit a bulk action; the shared-phone review remains before import confirmation.",
            "People import review/confirmation, successful vCard export, attachment staging, OS clipboard, and native share sheets are not captured here. Import and effect outcomes remain shell-owned; see room_people and room_link_picker behavior tests for supported interactions.",
            "Each fixture records its source behavior test or registered-command sequence in the fixture manifest; unsupported or native-owned work is stated here rather than drawn as completed."
        ]
    });
    std::fs::write(
        root.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest).expect("manifest encodes"),
    )
    .expect("manifest is written");
}

fn fresh_locked_locker_room_bytes() -> Vec<u8> {
    let locker_dir = tempfile::tempdir().expect("Locker fixture vault directory");
    let locker = phone(locker_dir.path());
    let locked_wall = open(&locker, "locker", "home", true);
    let locked_room = locked_wall.room.expect("Locker room");
    assert!(locked_room.secure, "fresh Core Locker root must be locked");
    let rendered = snapshot::render(&locked_room);
    assert!(
        locked_room.secure && rendered.contains("wall \"Your passwords and secure notes\""),
        "fixture must be the Core locked wall; rendered snapshot: {rendered}"
    );
    locked_room.encode_to_vec()
}

#[test]
fn locker_wall_fixture_matches_the_real_core_runtime() {
    let expected_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../mobile/androidApp/src/test/resources/locker_wall.pb");
    let expected = std::fs::read(&expected_path).unwrap_or_else(|error| {
        panic!("tracked real-Core Locker fixture is missing at {expected_path:?}: {error}")
    });
    assert_eq!(
        fresh_locked_locker_room_bytes(),
        expected,
        "Core Locker wall fixture drifted"
    );
}

/// Opt-in writer for the one small Room scene consumed by Android reading-order tests.
#[test]
#[ignore = "writes the locked Locker Room fixture under mobile/androidApp/build/review/rooms"]
fn emit_locker_wall_fixture_when_opted_in() {
    assert!(std::env::var("CENTRAID_REVIEW_CAPTURE").is_ok_and(|value| value == "1"));
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../mobile/androidApp/build/review/rooms");
    std::fs::create_dir_all(&root).expect("Locker fixture artifact directory exists");
    let bytes = fresh_locked_locker_room_bytes();
    std::fs::write(root.join("locker_wall.pb"), &bytes).expect("locked wall protobuf is written");
    std::fs::write(
        root.join("locker_wall.json"),
        serde_json::to_vec_pretty(&json!({
            "file": "locker_wall.pb",
            "screen_key": "locker",
            "scenario": "fresh registered vault renders its actual locked Locker wall",
            "source_test": "review_room_artifacts::emit_locker_wall_fixture_when_opted_in",
            "origin": "real Core registered vault + Room runtime",
            "owner_review_fixture": false,
            "native_owner_or_save_effect_performed": false
        }))
        .expect("Locker fixture metadata encodes"),
    )
    .expect("Locker fixture metadata is written");
}

fn fresh_calendar_year_room_bytes() -> Vec<u8> {
    let calendar_dir = tempfile::tempdir().expect("Calendar fixture vault directory");
    let calendar = phone(calendar_dir.path());
    command(
        &calendar,
        "container.create",
        json!({ "id": "01900000-0000-7000-8000-0000000c0001", "kind": "calendar", "title": "Family", "color": "petrol" }),
        "year-fixture-calendar",
    );
    command(
        &calendar,
        "event.propose",
        json!({
            "id": "01900000-0000-7000-8000-0000000c0002",
            "title": "Morning standup",
            "starts": "2026-11-02T09:00",
            "ends": "2026-11-02T09:30",
            "timing": "floating",
            "calendar_id": "01900000-0000-7000-8000-0000000c0001"
        }),
        "year-fixture-event",
    );
    let month = open(&calendar, "calendar", "calendar", true);
    let year = tap(&calendar, &month, "key/view/menu/year");
    let room = year.room.expect("Calendar Year Room");
    assert_eq!(room.key, "calendar");
    let Some(wire::room::State::Ready(ready)) = room.state.as_ref() else {
        panic!("real Core Calendar Year is ready")
    };
    let grid = ready
        .blocks
        .iter()
        .find_map(|block| match block.kind.as_ref() {
            Some(wire::room_block::Kind::CalendarGrid(grid)) => Some(grid),
            _ => None,
        })
        .expect("Calendar Year has a real Core calendar grid");
    assert_eq!(grid.days.len(), 365);
    let november_second = grid
        .days
        .iter()
        .find(|day| day.day == "2026-11-02")
        .expect("real November date");
    assert_eq!(november_second.label, "Mon 2 Nov");
    let november_first = grid
        .days
        .iter()
        .find(|day| day.day == "2026-11-01")
        .expect("first date of November");
    assert_eq!(november_first.month_label, "November");
    room.encode_to_vec()
}

/// Opt-in Core-derived scene for a Calendar Year layout review; never a committed full-room golden.
#[test]
#[ignore = "writes a real Core Calendar Year protobuf under mobile/androidApp/build/review/rooms"]
fn emit_calendar_year_fixture_when_opted_in() {
    assert_eq!(std::env::var("CENTRAID_REVIEW_CAPTURE").as_deref(), Ok("1"));
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../mobile/androidApp/build/review/rooms");
    std::fs::create_dir_all(&root).expect("Calendar fixture artifact directory exists");
    let bytes = fresh_calendar_year_room_bytes();
    std::fs::write(root.join("calendar_year.pb"), &bytes).expect("Calendar fixture is written");
    std::fs::write(
        root.join("calendar_year.json"),
        serde_json::to_vec_pretty(&json!({
            "file": "calendar_year.pb",
            "screen_key": "calendar",
            "scenario": "real Core Calendar Year opened through the actual view filter",
            "source_test": "review_room_artifacts::emit_calendar_year_fixture_when_opted_in",
            "origin": "real Core registered vault + Calendar room runtime",
            "full_room_png_is_artifact_only": true,
            "native_owner_or_save_effect_performed": false
        }))
        .expect("Calendar fixture metadata encodes"),
    )
    .expect("Calendar fixture metadata is written");
}
