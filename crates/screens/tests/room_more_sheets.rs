//! Every app's More sheet as its board draws it (#1214, W-4, O-16): titled with the app's name, a
//! glyph tile on every row, the board's subtitles, a chevron on a row that goes somewhere, and the
//! board's order, with the stop row last.

use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_vault::clock::{FixedClock, SeededIds};

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_795_687_200_000;

fn phone(dir: &std::path::Path) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the vector parses")
        .seed();
    let handle = Core::open(
        CoreConfig::new(dir.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("more")),
            ),
    )
    .expect("the core opens");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("it founds");
    centraid_screens::attach(&handle);
    handle
}

fn more_of(handle: &Handle, key: &str) -> wire::RoomMenu {
    let shown = match handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::Open(wire::RoomOpen {
                    key: key.to_owned(),
                    tab: key.to_owned(),
                    root: true,
                    ..Default::default()
                })),
            })),
        })
        .expect("the room call answers")
        .kind
    {
        Some(wire::response::Kind::Room(answer)) => answer.shown,
        other => panic!("not a room answer: {other:?}"),
    };
    let room = shown
        .into_iter()
        .last()
        .and_then(|shown| shown.room)
        .expect("a room");
    room.band
        .and_then(|band| band.more)
        .unwrap_or_else(|| panic!("{key} has no More sheet"))
}

/// The rows as `label | secondary`, in order.
fn rows(menu: &wire::RoomMenu) -> Vec<String> {
    menu.sections
        .iter()
        .flat_map(|section| section.items.iter())
        .map(|item| {
            if item.secondary.is_empty() {
                item.label.clone()
            } else {
                format!("{} | {}", item.label, item.secondary)
            }
        })
        .collect()
}

fn assert_sheet(handle: &Handle, key: &str, title: &str, want: &[&str]) {
    let menu = more_of(handle, key);
    assert_eq!(
        menu.title, title,
        "{key}'s More sheet is titled with the app"
    );
    assert!(menu.sheet, "{key}'s More is a sheet");
    assert_eq!(rows(&menu), want, "{key}'s More rows in board order");
    for item in menu
        .sections
        .iter()
        .flat_map(|section| section.items.iter())
    {
        assert!(!item.icon.is_empty(), "{key}: `{}` has a tile", item.label);
        assert_eq!(
            item.chevron, !item.destructive,
            "{key}: `{}` draws a chevron only when it is no stop",
            item.label
        );
    }
}

#[test]
fn every_more_sheet_is_titled_tiled_and_in_board_order() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());

    assert_sheet(
        &handle,
        "money",
        "Money",
        &[
            "Accounts | Balances and statement checks",
            "Categories | Groups and categories",
            "Rules | Name and file rows",
            "Budgets | Monthly plans by category",
            "Recurring | Bills and income that repeat",
            "Transfers | Moves between your accounts",
            "Add transaction | Enter one by hand",
            "Match lines | Pair statement lines with entries",
            "Match dismissals | Pairs you turned down",
            "Import statement | CSV, OFX or QFX",
            "Export | Transactions as a spreadsheet",
            "Trash | 30 days, then erased",
        ],
    );
    assert_sheet(
        &handle,
        "notes",
        "Notes",
        &[
            "Import",
            "Tags | Every tag and its notes",
            "Export",
            "Trash | 30 days, then erased",
        ],
    );
    assert_sheet(
        &handle,
        "health",
        "Health",
        &[
            "Connect Health | Changes on your phone come in. Nothing here is written back.",
            "Vitals | Weight, blood pressure, glucose",
            "Workout kinds | Names for your workouts",
            "Export | Daily totals and workouts as a spreadsheet",
            "Trash | 30 days, then erased",
        ],
    );
    assert_sheet(
        &handle,
        "docs",
        "Docs",
        &[
            "Connect a folder | Changes on your phone come in. Nothing here is written back.",
            "Connected folders | Folders read from Files",
            "Export | Your files as one archive",
            "Trash | 30 days, then erased",
        ],
    );
    assert_sheet(
        &handle,
        "calendar",
        "Calendar",
        &[
            "Connect Calendar | Changes on your phone come in. Nothing here is written back.",
            "Import .ics | Events from a calendar file",
            "Export",
            "Trash | 30 days, then erased",
        ],
    );
}

/// Disconnect is the one confirm the boards draw with Cancel beside a filled red button
/// (CalendarStopPhone, PeopleStopContacts; W-11); a delete keeps the stacked outline.
#[test]
fn stop_following_confirms_side_by_side_filled() {
    let dir = tempfile::tempdir().unwrap();
    let handle = phone(dir.path());
    let shown = match handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::Open(wire::RoomOpen {
                    key: "follow/stop/calendar".to_owned(),
                    tab: "calendar".to_owned(),
                    ..Default::default()
                })),
            })),
        })
        .expect("the room call answers")
        .kind
    {
        Some(wire::response::Kind::Room(answer)) => answer.shown,
        other => panic!("not a room answer: {other:?}"),
    };
    let room = shown
        .into_iter()
        .last()
        .and_then(|s| s.room)
        .expect("a room");
    let Some(wire::room::State::Ready(ready)) = room.state else {
        panic!("the confirm is ready")
    };
    let confirm = ready
        .blocks
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Confirm(confirm)) => Some(confirm.clone()),
            _ => None,
        })
        .expect("a confirm block");
    assert_eq!(confirm.class(), wire::RoomConfirmClass::Filled);
}
