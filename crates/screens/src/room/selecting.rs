//! A list while the member is selecting, dressed one way for every app (#1301): an empty circle on
//! everything that can be picked, nothing else on the page, and the keys grey until something is.

use centraid_api_proto::core_v1 as wire;

use super::selector::{Act, Handler, Sel};
use super::ui::Ui;
use crate::strings::shared;

const EN: crate::strings::Locale = crate::strings::Locale::En;

/// A bar with words under its glyphs holds this many beside Move to trash; the rest go in "…".
const BAR_VERBS: usize = 3;
const SELECT_ALL: &str = "selection/all";

/// `act` over `ids`; with nothing picked, a key that is drawn grey and does nothing.
pub(super) fn act(ids: &[String], act: Act) -> Handler {
    if ids.is_empty() {
        Handler::Tag("selection/none".to_owned())
    } else {
        Handler::Act(act)
    }
}

/// The page `route` names for `ids`, on the same terms.
pub(super) fn page(ids: &[String], route: impl FnOnce(&[String]) -> String) -> Handler {
    if ids.is_empty() {
        Handler::Tag("selection/none".to_owned())
    } else {
        Handler::Open(route(ids))
    }
}

fn icon(selector: &str) -> &'static str {
    match selector.rsplit('/').next().unwrap_or_default() {
        "send" => "Share",
        "album" => "Image",
        "categorize" => "Layers",
        "organize" => "Tag",
        "move" => "Folder",
        "star" | "unstar" => "Star",
        "trash" => "Trash",
        _ => "",
    }
}

pub(super) fn header(
    header: &mut wire::RoomHeader,
    sel: &mut Sel,
    ui: &Ui,
    label: &str,
    actions: Vec<wire::RoomMenuItem>,
) -> wire::RoomSelection {
    let some = ui.picked_count() > 0;
    let mut kept = Vec::new();
    let mut away = Vec::new();
    for mut item in actions {
        item.enabled &= some;
        if item.icon.is_empty() {
            icon(&item.selector_id).clone_into(&mut item.icon);
        }
        if item.destructive {
            away.push(item);
        } else {
            kept.push(item);
        }
    }
    let mut more = vec![super::blocks::menu_item(
        sel,
        SELECT_ALL,
        &shared::selection_select_all(EN),
        Handler::SelectAll,
    )];
    more.extend(kept.split_off(kept.len().min(BAR_VERBS)));
    let menu = super::blocks::menu(
        "selection/more",
        vec![super::blocks::menu_section("", more)],
        sel,
    );
    let done = sel.on("selection/done", Handler::SelectMode(false));
    header.title = if some {
        label.to_owned()
    } else {
        shared::selection_none(EN)
    };
    header.filter = None;
    header.lead = None;
    header.keys = vec![
        wire::RoomKey {
            selector_id: menu.selector_id.clone(),
            role: wire::RoomKeyRole::Menu.into(),
            icon: "MoreHoriz".to_owned(),
            label: shared::menu_more(EN),
            enabled: true,
            menu: Some(menu),
            ..wire::RoomKey::default()
        },
        wire::RoomKey {
            selector_id: done.clone(),
            role: wire::RoomKeyRole::Word.into(),
            label: shared::kit_done(EN),
            enabled: true,
            ..wire::RoomKey::default()
        },
    ];
    kept.extend(away);
    wire::RoomSelection {
        on: true,
        count: u32::try_from(ui.picked_count()).unwrap_or(u32::MAX),
        done_selector_id: done,
        actions: kept,
    }
}

/// Leaves only what can be picked on the page, each with its circle.
pub(super) fn dress(room: &mut wire::Room, sel: &Sel, ui: &Ui) {
    if !room.selection.as_ref().is_some_and(|bar| bar.on) {
        return;
    }
    let mut more = ui.search_pending || ui.search_indexing || ui.search_next().is_some();
    if let Some(wire::room::State::Ready(ready)) = room.state.as_mut() {
        ready
            .blocks
            .retain_mut(|block| pickable(block, sel, ui, &mut more));
    }
    let label = if let Some(limit) = ui.pick_all_limit() {
        shared::selection_select_up_to(EN, limit as u64)
    } else if more {
        shared::selection_select_loaded(EN)
    } else {
        return;
    };
    if let Some(action) = room
        .header
        .iter_mut()
        .flat_map(|header| &mut header.keys)
        .filter_map(|key| key.menu.as_mut())
        .flat_map(|menu| &mut menu.sections)
        .flat_map(|section| &mut section.items)
        .find(|item| item.selector_id == SELECT_ALL)
    {
        action.label = label;
    }
}

fn pickable(block: &mut wire::RoomBlock, sel: &Sel, ui: &Ui, more: &mut bool) -> bool {
    use wire::room_block::Kind;
    match block.kind.as_mut() {
        Some(Kind::Row(row)) => {
            let Some(id) = sel.picks(&row.selector_id) else {
                return false;
            };
            row.picking = true;
            row.selected = ui.is_picked(id);
            row.menu = None;
            row.menu_key = false;
            row.swipe = None;
            row.swipe_before.clear();
            row.toggle = None;
            row.chevron = false;
            row.info_selector_id.clear();
            row.remove_selector_id.clear();
            if row
                .mark
                .as_ref()
                .is_some_and(|mark| matches!(mark.kind, Some(wire::room_mark::Kind::Check(_))))
            {
                row.mark = None;
            }
            true
        }
        Some(Kind::DocCards(cards)) => {
            for card in &mut cards.cards {
                card.picking = true;
                card.menu = None;
            }
            true
        }
        Some(Kind::PhotoGrid(grid)) => {
            *more |= !grid.next_page_selector_id.is_empty() || grid.newer_count.unwrap_or(0) > 0;
            grid.selecting = true;
            true
        }
        Some(Kind::Empty(_)) => true,
        Some(Kind::Section(section)) => {
            *more |= !section.next_page_selector_id.is_empty();
            section.trailing = None;
            section.menu = None;
            section
                .blocks
                .retain_mut(|block| pickable(block, sel, ui, more));
            !section.blocks.is_empty() || !section.next_page_selector_id.is_empty()
        }
        _ => false,
    }
}
