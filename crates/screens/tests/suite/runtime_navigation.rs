use std::time::Duration;

use centraid_api_proto::core_v1 as wire;
use centraid_screens::screen::{Ctx, Screen};
use centraid_screens::testing::Driver;
use centraid_screens::{Registry, Runtime};
use wire::screen_event::Kind as E;

struct TimerScreen {
    pending: bool,
}

impl Screen for TimerScreen {
    fn update(&mut self, event: wire::ScreenEvent, ctx: &Ctx) -> Vec<wire::Effect> {
        use wire::effect::Kind;
        let haptic = wire::Effect {
            kind: Some(Kind::Haptic(wire::Haptic {
                kind: wire::HapticKind::Success as i32,
            })),
        };
        match event.kind {
            Some(E::Settings(_)) => {
                self.pending = true;
                ctx.start_timer("finish", Duration::from_millis(100));
                vec![
                    wire::Effect {
                        kind: Some(Kind::OwnerCheck(Default::default())),
                    },
                    haptic,
                ]
            }
            Some(E::TimerFired(fired)) if fired.timer == "finish" => {
                self.pending = false;
                vec![haptic]
            }
            Some(E::EffectResult(result))
                if matches!(
                    result.outcome,
                    Some(wire::effect_result::Outcome::Failed(_))
                ) =>
            {
                self.pending = false;
                ctx.cancel_timer("finish");
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn view(&self, _: &Ctx) -> wire::ViewState {
        wire::ViewState {
            kind: Some(wire::view_state::Kind::Settings(wire::SettingsState {
                title: if self.pending { "pending" } else { "ready" }.to_owned(),
                ..Default::default()
            })),
            ..Default::default()
        }
    }
}

fn route() -> wire::Route {
    wire::Route {
        screen: "test.timer".to_owned(),
        ..Default::default()
    }
}

fn driver() -> Driver {
    Driver::with_runtime(Runtime::new(
        Registry::default().with("test.timer", |_| {
            Some(Box::new(TimerScreen { pending: false }))
        }),
        vec![("test".to_owned(), route())],
    ))
}

fn root(driver: &Driver) -> u64 {
    driver.navigation.as_ref().expect("navigation").tabs[0].entries[0].instance
}

#[test]
fn starting_opens_and_draws_the_root() {
    let mut driver = driver();
    driver.start();
    assert_eq!(driver.settings_view(root(&driver)).title, "ready");
}

#[test]
fn the_runtime_delivers_effects_in_order_and_fires_the_timer() {
    let mut driver = driver();
    driver.start();
    let id = root(&driver);
    let update = driver.send(id, E::Settings(Default::default()));
    let asked: Vec<_> = update
        .effects
        .iter()
        .map(|request| request.effect.as_ref().unwrap().kind.as_ref().unwrap())
        .collect();
    assert!(matches!(
        asked.as_slice(),
        [
            wire::effect::Kind::OwnerCheck(_),
            wire::effect::Kind::Haptic(_)
        ]
    ));
    assert_eq!(driver.settings_view(id).title, "pending");
    driver.effects.clear();
    driver.pump(Duration::from_millis(600));
    assert_eq!(driver.effects.len(), 1);
    assert!(matches!(
        &driver.effects[0].effect.as_ref().unwrap().kind,
        Some(wire::effect::Kind::Haptic(_))
    ));
    assert_eq!(driver.settings_view(id).title, "ready");
}

#[test]
fn a_failed_effect_cancels_the_timer() {
    let mut driver = driver();
    driver.start();
    let id = root(&driver);
    driver.send(id, E::Settings(Default::default()));
    driver.effects.drain(1..);
    driver.answer_effect(wire::effect_result::Outcome::Failed(wire::EffectFailed {
        reason: "denied".to_owned(),
        denied: true,
        ..Default::default()
    }));
    driver.pump(Duration::from_millis(400));
    assert!(driver.effects.is_empty());
    assert_eq!(driver.settings_view(id).title, "ready");
}

#[test]
fn a_second_start_changes_nothing() {
    let mut driver = driver();
    driver.start();
    let again = driver.start();
    assert_eq!(again.views.len(), 1, "a snapshot repeats the one view");
    assert_eq!(driver.navigation.as_ref().unwrap().tabs.len(), 1);
}

#[test]
fn the_stack_is_rusts_and_a_back_swipe_is_an_event() {
    let mut driver = driver();
    driver.start();
    let first = root(&driver);
    let pushed = driver.nav(wire::nav_event::Kind::Push(wire::NavPush {
        tab: "test".to_owned(),
        route: Some(route()),
    }));
    assert_eq!(pushed.views.len(), 1, "the pushed screen arrives drawn");
    let nav = driver.navigation.clone().unwrap();
    let entries = &nav.tabs[0].entries;
    assert_eq!(entries.len(), 2);
    let second = entries[1].instance;
    assert_ne!(first, second);

    let popped = driver.nav(wire::nav_event::Kind::Popped(wire::NavPopped {
        tab: "test".to_owned(),
        instance: second,
    }));
    assert_eq!(popped.closed, vec![second]);
    assert_eq!(driver.navigation.as_ref().unwrap().tabs[0].entries.len(), 1);
    assert!(!driver.views.contains_key(&second));

    // The root cannot be popped away.
    driver.nav(wire::nav_event::Kind::Popped(wire::NavPopped {
        tab: "test".to_owned(),
        instance: first,
    }));
    assert_eq!(driver.navigation.as_ref().unwrap().tabs[0].entries.len(), 1);
}

#[test]
fn a_late_effect_reply_cannot_reach_the_screen_underneath() {
    let mut driver = driver();
    driver.start();
    driver.nav(wire::nav_event::Kind::Push(wire::NavPush {
        tab: "test".to_owned(),
        route: Some(route()),
    }));
    let instance = driver.navigation.as_ref().unwrap().tabs[0].entries[1].instance;
    driver.send(instance, E::Settings(Default::default()));
    driver.nav(wire::nav_event::Kind::Popped(wire::NavPopped {
        tab: "test".to_owned(),
        instance,
    }));
    let reply = driver.answer_effect(wire::effect_result::Outcome::Failed(Default::default()));
    assert!(reply.views.is_empty());
    assert!(reply.effects.is_empty());
    assert_eq!(driver.settings_view(root(&driver)).title, "ready");
    for (id, kind) in [
        (instance, E::Appeared(Default::default())),
        (
            999,
            E::EffectResult(wire::EffectResult {
                effect_id: 1,
                ..Default::default()
            }),
        ),
    ] {
        assert!(
            driver
                .try_call(wire::screen_request::Kind::Send(wire::InstanceEvent {
                    instance: id,
                    event: Some(wire::ScreenEvent { kind: Some(kind) }),
                }))
                .is_err()
        );
    }
}

#[test]
fn an_unknown_route_tab_or_instance_is_refused_by_name() {
    let mut driver = driver();
    driver.start();
    let bad_route = driver.try_call(wire::screen_request::Kind::Nav(wire::NavEvent {
        kind: Some(wire::nav_event::Kind::Push(wire::NavPush {
            tab: "test".to_owned(),
            route: Some(wire::Route {
                sheet: false,
                screen: "nowhere".to_owned(),
                args: None,
            }),
        })),
    }));
    assert!(bad_route.is_err());
    let bad_tab = driver.try_call(wire::screen_request::Kind::Nav(wire::NavEvent {
        kind: Some(wire::nav_event::Kind::SelectTab(wire::NavSelectTab {
            tab: "ghost".to_owned(),
        })),
    }));
    assert!(bad_tab.is_err());
    let bad_instance = driver.try_call(wire::screen_request::Kind::Send(wire::InstanceEvent {
        instance: 999,
        event: Some(wire::ScreenEvent {
            kind: Some(E::Appeared(wire::Appeared {})),
        }),
    }));
    assert!(bad_instance.is_err());
}

#[test]
fn a_core_with_no_runtime_refuses_the_screen_door_by_name() {
    let dir = centraid_ontology::scratch::scratch_dir();
    std::fs::create_dir_all(&dir).unwrap();
    let handle =
        centraid_core::Core::open(centraid_core::CoreConfig::new(dir.join("v.db"))).unwrap();
    let refused = handle.call(&wire::Request {
        kind: Some(wire::request::Kind::Screen(Box::new(wire::ScreenRequest {
            kind: Some(wire::screen_request::Kind::Snapshot(
                wire::SnapshotRequest {},
            )),
        }))),
    });
    assert!(refused.is_err());
}
