use centraid_api_proto::core_v1 as wire;

use crate::room_support::{open, phone, tap};

#[test]
fn the_downloads_sheet_ends_in_one_primary_done_in_its_foot() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = phone(dir.path(), "downloads");
    open(&handle, "settings", true);
    let shown = open(&handle, "settings/downloads", false);
    let room = shown.room.as_ref().expect("a room");
    assert_eq!(room.kind(), wire::RoomKind::Sheet);
    assert!(
        room.header
            .as_ref()
            .is_none_or(|header| header.keys.is_empty()),
        "the header carries no Done key: {:?}",
        room.header
    );
    let foot = room.foot.as_ref().expect("Done is the sheet's foot");
    assert_eq!(foot.label, "Done");
    assert!(foot.primary && foot.enabled);
    let Some(wire::room::State::Ready(ready)) = &room.state else {
        panic!("not ready: {room:?}");
    };
    let choices = ready
        .blocks
        .iter()
        .filter_map(|block| match &block.kind {
            Some(wire::room_block::Kind::Choice(choice)) => Some(choice.options.len()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(choices, [3], "the three rules stay above it");

    let closed = tap(&handle, shown.instance, &foot.selector_id);
    assert!(
        closed.shown.iter().all(|shown| shown
            .room
            .as_ref()
            .is_some_and(|room| room.key == "settings")),
        "Done closes the sheet and shows Settings: {closed:?}"
    );
}
