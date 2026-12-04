use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;

pub fn settle(handle: &Handle, mut shown: wire::RoomShown) -> wire::RoomShown {
    let pending = |shown: &wire::RoomShown| {
        shown
            .room
            .as_ref()
            .and_then(|r| r.search.as_ref())
            .is_some_and(|s| s.feedback == "Searching…")
    };
    if !pending(&shown) {
        return shown;
    }
    let instance = shown.instance;
    let term = shown
        .room
        .as_ref()
        .and_then(|r| r.search.as_ref())
        .expect("search")
        .term
        .clone();
    for _ in 0..10_000 {
        let event = handle
            .next_event(std::time::Duration::from_secs(60))
            .expect("event queue")
            .expect("search worker completes");
        if let Some(wire::event::Kind::Room(next)) = event.kind
            && next.instance == instance
            && next.revision >= shown.revision
            && next
                .room
                .as_ref()
                .and_then(|r| r.search.as_ref())
                .is_some_and(|s| s.term == term)
        {
            shown = *next;
            if !pending(&shown) {
                return shown;
            }
        }
    }
    panic!("search did not settle within the event count bound");
}
