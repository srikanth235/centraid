//! R7 (#1219): a verb that a row offers on a long-press is never only there. Every verb in a row's
//! menu is also on the item's own page, on the list's own header or its funnel menu (Select, a mode of the list), or the
//! row draws a trailing "…" key (`menu_key`). The demo
//! world is every app's list with real rows; each offender is named, not counted.

use std::collections::BTreeSet;
use std::path::PathBuf;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_demo::{DEMO_VAULT_INDEX, Options, demo_seed, seed_with};
use centraid_screens::room::snapshot;
use wire::room_block::Kind as B;

const APPS: &[(&str, &str)] = &[
    ("calendar", "calendar"),
    ("reminders", "reminders"),
    ("notes", "notes"),
    ("notes/journal", "notes"),
    ("people", "people"),
    ("docs", "docs"),
    ("money", "money"),
    ("health", "health"),
    ("photos", "photos"),
];

/// Verbs whose home is the tap itself or a mode of the list, not the item's page.
const THE_TAP_ITSELF: &[&str] = &["Open"];

fn phone(dir: &std::path::Path) -> Handle {
    let path: PathBuf = dir.join("vault.db");
    let world: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../mobile/scripts/demo-world.json"),
        )
        .expect("the demo world is in the repo"),
    )
    .expect("the demo world is JSON");
    seed_with(
        &world,
        &path,
        &Options {
            today: Some("2026-11-04".to_owned()),
            locker_seed: Some(demo_seed().expect("the demo words parse")),
        },
    )
    .expect("the demo world seeds");
    let seed = centraid_identity::RecoveryPhrase::parse(centraid_demo::DEMO_WORDS)
        .expect("the demo words parse")
        .seed();
    let handle = Core::open(CoreConfig::new(path).with_seed(seed, DEMO_VAULT_INDEX))
        .expect("the core opens");
    handle
        .open_own_bytes(dir.join("vault.bytes"))
        .expect("the byte store opens");
    centraid_screens::attach(&handle);
    handle
}

fn room_call(handle: &Handle, kind: wire::room_request::Kind) -> Vec<wire::RoomShown> {
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(kind),
            })),
        })
        .expect("room call answers")
        .kind
        .expect("an answer");
    match answer {
        wire::response::Kind::Room(resp) => resp.shown,
        other => panic!("not a room response: {other:?}"),
    }
}

fn rows_of<'a>(blocks: &'a [wire::RoomBlock], out: &mut Vec<&'a wire::RoomRow>) {
    for block in blocks {
        match block.kind.as_ref() {
            Some(B::Row(row)) => out.push(row),
            Some(B::Section(section)) => rows_of(&section.blocks, out),
            Some(B::Linked(linked)) => out.extend(linked.items.iter()),
            Some(B::Attachments(attachments)) => out.extend(attachments.items.iter()),
            Some(B::MentionedIn(mentioned)) => out.extend(mentioned.items.iter()),
            _ => {}
        }
    }
}

fn labels(menu: &wire::RoomMenu) -> Vec<String> {
    menu.sections
        .iter()
        .flat_map(|section| section.items.iter())
        .flat_map(|item| {
            std::iter::once(item.label.clone())
                .chain(item.submenu.iter().map(|sub| sub.label.clone()))
        })
        .collect()
}

#[test]
fn every_long_press_verb_is_also_on_the_items_page_or_a_trailing_key() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let mut offenders: BTreeSet<String> = BTreeSet::new();
    let mut checked = 0_usize;
    for (app, tab) in APPS {
        let root = room_call(
            &handle,
            wire::room_request::Kind::Open(wire::RoomOpen {
                key: (*app).to_owned(),
                tab: (*tab).to_owned(),
                root: true,
                ..Default::default()
            }),
        )
        .remove(0);
        let Some(wire::room::State::Ready(ready)) =
            root.room.as_ref().and_then(|room| room.state.as_ref())
        else {
            continue;
        };
        let header_keys: Vec<String> = root
            .room
            .as_ref()
            .and_then(|room| room.header.as_ref())
            .map(|header| {
                let mut seen: Vec<String> =
                    header.keys.iter().map(|key| key.label.clone()).collect();
                if let Some(menu) = header
                    .filter
                    .as_ref()
                    .and_then(|filter| filter.menu.as_ref())
                {
                    seen.extend(labels(menu));
                }
                seen
            })
            .unwrap_or_default();
        let mut rows = Vec::new();
        rows_of(&ready.blocks, &mut rows);
        let mut seen_verbs: BTreeSet<String> = BTreeSet::new();
        for row in rows
            .into_iter()
            .filter(|row| row.menu.is_some() && !row.menu_key && !row.selector_id.is_empty())
        {
            let menu = row.menu.as_ref().unwrap();
            let verbs: Vec<String> = labels(menu)
                .into_iter()
                .filter(|label| !THE_TAP_ITSELF.contains(&label.as_str()))
                .collect();
            if verbs.iter().all(|verb| seen_verbs.contains(verb)) {
                continue;
            }
            let page = room_call(
                &handle,
                wire::room_request::Kind::Send(wire::RoomSend {
                    instance: root.instance,
                    event: Some(wire::RoomEvent {
                        kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                            selector_id: row.selector_id.clone(),
                        })),
                    }),
                }),
            )
            .remove(0);
            let Some(page_room) = page.room.as_ref() else {
                continue;
            };
            let text = snapshot::render(page_room);
            checked += 1;
            for verb in verbs {
                seen_verbs.insert(verb.clone());
                if !text.contains(&format!("\"{verb}\"")) && !header_keys.contains(&verb) {
                    offenders.insert(format!(
                        "{app}: \"{verb}\" on a row's long-press ({}) is not on its page ({})",
                        row.selector_id.split('/').next().unwrap_or_default(),
                        page_room.key
                    ));
                }
            }
            room_call(
                &handle,
                wire::room_request::Kind::Send(wire::RoomSend {
                    instance: page.instance,
                    event: Some(wire::RoomEvent {
                        kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                            selector_id: "back".to_owned(),
                        })),
                    }),
                }),
            );
        }
    }
    assert!(checked > 0, "the demo world has rows with long-press menus");
    assert!(
        offenders.is_empty(),
        "a verb only a long-press reaches:\n{}",
        offenders.into_iter().collect::<Vec<_>>().join("\n")
    );
}
