//! THE HOME TAB'S ROOT: a page with nothing on it, until the shell frame fills it. It still hears
//! the restore asked of Home (the damaged screen's reopen, Backup's Restore) and opens the entry.

use centraid_api_proto::core_v1 as wire;

use crate::screen::{Ctx, Screen};

struct Home;

/// The registry factory.
#[must_use]
pub fn build(_route: &wire::Route) -> Option<Box<dyn Screen>> {
    Some(Box::new(Home))
}

impl Screen for Home {
    fn update(&mut self, event: wire::ScreenEvent, _ctx: &Ctx) -> Vec<wire::Effect> {
        let Some(wire::screen_event::Kind::Home(wire::HomeEvent {
            kind: Some(wire::home_event::Kind::Restore(_)),
        })) = event.kind
        else {
            return Vec::new();
        };
        vec![wire::Effect {
            kind: Some(wire::effect::Kind::OpenRoute(wire::OpenRoute {
                route: Some(crate::custody::routes::restore()),
            })),
        }]
    }

    fn view(&self, _ctx: &Ctx) -> wire::ViewState {
        wire::ViewState::default()
    }
}
