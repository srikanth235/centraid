use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_screens::room::{
    Build, Event, Input, Outcome, Registry, RoomRuntime, RoomScreen, frame::room, selector::Handler,
};

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";

struct EffectSource;

impl RoomScreen for EffectSource {
    fn key(&self) -> String {
        "test/covered-effect".to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        b.sel.on("ask", Handler::Tag("ask".to_owned()));
        room(wire::RoomKind::Home, &self.key())
            .title("Effect source")
            .ready(Vec::new())
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match (tag, input) {
            ("ask", Input::Tap) => Outcome::effect(
                "finish",
                wire::shell_effect::Kind::PickFile(wire::ShellPickFile::default()),
            ),
            ("finish", Input::Effect(_)) => Outcome::push("test/effect-result"),
            _ => Outcome::default(),
        }
    }
}

struct Page(&'static str);

impl RoomScreen for Page {
    fn key(&self) -> String {
        self.0.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let frame = room(wire::RoomKind::Home, &self.key())
            .title(self.0)
            .back(&mut b.sel, "Back");
        frame.ready(Vec::new()).build()
    }
}

fn handle() -> (tempfile::TempDir, Handle) {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the recovery phrase parses")
        .seed();
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = Core::open(CoreConfig::new(dir.path().join("vault.db")).with_seed(seed, 0))
        .expect("core opens");
    let registry = centraid_screens::room::shell::registry().merge(
        Registry::new()
            .exact("test/covered-effect", || Box::new(EffectSource))
            .exact("test/cover", || Box::new(Page("test/cover")))
            .exact("test/effect-result", || {
                Box::new(Page("test/effect-result"))
            }),
    );
    handle.attach_rooms(Arc::new(RoomRuntime::new(registry)));
    (dir, handle)
}

fn call(handle: &Handle, kind: wire::room_request::Kind) -> wire::RoomResponse {
    let response = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(kind),
            })),
        })
        .expect("RoomHost answers")
        .kind
        .expect("response kind exists");
    let wire::response::Kind::Room(response) = response else {
        panic!("expected a RoomResponse")
    };
    response
}

#[test]
fn host_returns_pop_then_replayed_navigation_for_a_covered_effect() {
    let (_dir, handle) = handle();
    let opened = call(
        &handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "test/covered-effect".to_owned(),
            tab: "home".to_owned(),
            root: true,
            ..Default::default()
        }),
    );
    let source = opened.shown.last().expect("source is shown");
    let ask = call(
        &handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: source.instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                    selector_id: "ask".to_owned(),
                })),
            }),
        }),
    );
    let effect = ask
        .effects
        .iter()
        .find(|effect| matches!(effect.kind, Some(wire::shell_effect::Kind::PickFile(_))))
        .expect("source requested a picker");
    let cover = call(
        &handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "test/cover".to_owned(),
            tab: "home".to_owned(),
            root: false,
            ..Default::default()
        }),
    );

    let covered_result = call(
        &handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: source.instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::EffectResult(
                    wire::ShellEffectResult {
                        effect_id: effect.effect_id,
                        outcome: Some(wire::shell_effect_result::Outcome::Failed(
                            wire::ShellFailed::default(),
                        )),
                    },
                )),
            }),
        }),
    );
    assert!(covered_result.shown.is_empty());

    let cover_instance = cover.shown.last().expect("cover is shown").instance;
    let back = call(
        &handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance: cover_instance,
            event: Some(wire::RoomEvent {
                kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
                    selector_id: "back".to_owned(),
                })),
            }),
        }),
    );
    assert_eq!(back.shown.len(), 2);
    assert_eq!(
        back.shown[0].transition,
        wire::RoomTransition::Pop as i32,
        "the shell first removes the covered page"
    );
    assert_eq!(back.shown[0].instance, source.instance);
    assert_eq!(
        back.shown[1].transition,
        wire::RoomTransition::Push as i32,
        "the deferred handler's navigation follows the pop"
    );
    assert_eq!(back.shown[1].depth, 2);
}
