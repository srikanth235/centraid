//! An app's More sheet as the boards draw it (#1214, W-4): the app's name as its title, a glyph
//! tile and a subtitle on each row, a chevron on a row that goes somewhere, the following rows
//! first and the stop row last.

use centraid_api_proto::core_v1 as wire;

use super::blocks;
use super::selector::{Handler, Sel};
use crate::strings::{Locale, follow as follow_words, shared};

const EN: Locale = Locale::En;

/// One row that opens a page or runs a verb.
pub(crate) fn row(
    sel: &mut Sel,
    id: &str,
    label: &str,
    secondary: &str,
    icon: &str,
    handler: Handler,
) -> wire::RoomMenuItem {
    let mut item = blocks::menu_item(sel, id, label, handler);
    item.secondary = secondary.to_owned();
    item.icon = icon.to_owned();
    item.chevron = true;
    item
}

/// The Trash row every app's sheet ends its own rows with.
pub(crate) fn trash(sel: &mut Sel, handler: Handler) -> wire::RoomMenuItem {
    row(
        sel,
        "more/trash",
        &shared::trash_entry(EN),
        &shared::trash_entry_meta(EN),
        "Trash",
        handler,
    )
}

/// The glyph a `follow::items` row wears: stop, the phone's settings, or connect.
pub(crate) fn follow_icon(item: &wire::RoomMenuItem) -> &'static str {
    if item.destructive {
        "Stop"
    } else if item.label == follow_words::open_settings_row(EN) {
        "Settings"
    } else {
        "Refresh"
    }
}

/// The sheet: `follow` is what `follow::items` made for the app's phone store.
pub(crate) fn sheet(
    sel: &mut Sel,
    title: &str,
    follow: Vec<wire::RoomMenuItem>,
    rows: Vec<wire::RoomMenuItem>,
) -> wire::RoomMenu {
    let (stop, following): (Vec<_>, Vec<_>) = follow
        .into_iter()
        .map(|mut item| {
            item.icon = follow_icon(&item).to_owned();
            item.chevron = !item.destructive;
            item
        })
        .partition(|item| item.destructive);
    let items = following.into_iter().chain(rows).chain(stop).collect();
    let mut menu = blocks::menu("band/more/menu", vec![blocks::menu_section("", items)], sel);
    menu.title = title.to_owned();
    menu.sheet = true;
    menu
}
