//! NO VAULT CONTENT IN THE LOG (#1202, S10).
//!
//! A representative run of the core is driven against a real gateway with seeded secrets in every
//! place a member keeps one: a note's title and body, a Locker item's password (offered in the
//! clear, which the Locker refuses), and the recovery words the vault's keys come from. Every
//! `tracing` line, at TRACE, from every thread, is captured, and none may hold any of them.
//!
//! The run covers the paths that log: pairing, a pass, a gateway that goes away mid-pass, a
//! refused command, a command that errors, forgetting the gateway. The capture is a process-wide
//! default subscriber (the one place a callsite's cached interest cannot hide a line), so this
//! file holds one test.

use crate::common;

use std::io::Write;
use std::sync::{Arc, Mutex};

use serde_json::json;

use common::*;

#[derive(Clone, Default)]
struct Kept(Arc<Mutex<Vec<u8>>>);

impl Write for Kept {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .expect("the log lock")
            .extend_from_slice(buffer);
        Ok(buffer.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl tracing_subscriber::fmt::MakeWriter<'_> for Kept {
    type Writer = Self;

    fn make_writer(&self) -> Self::Writer {
        self.clone()
    }
}

const TITLE: &str = "SECRET-TITLE-hk4w9q-visa-pin";
const BODY: &str = "SECRET-BODY-r2m8zt-the-safe-is-under-the-stairs";
const PASSWORD: &str = "SECRET-PASSWORD-v6n3xj-hunter2";
const LABEL: &str = "SECRET-LABEL-p5c7ld-bank";
const FILL_KEY: &str = "SECRET-FILL-KEY-0123456789abcdef";

#[test]
fn a_driven_run_writes_no_vault_content_to_the_log() {
    let kept = Kept::default();
    tracing::subscriber::set_global_default(
        tracing_subscriber::fmt()
            .with_writer(kept.clone())
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .finish(),
    )
    .expect("this binary installs one subscriber");
    tracing::callsite::rebuild_interest_cache();

    let gateway = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let folder = dir.path().join("locker-fill");
    std::fs::create_dir(&folder).expect("a folder");
    let phone = phone_with(dir.path(), |mut config| {
        config.filling = centraid_core::locker_fill::keeper::Keeper::at(folder, |_, now_ms| {
            centraid_core::locker_fill::backup::Backup::Works {
                from_ms: now_ms,
                until_ms: i64::MAX,
            }
        });
        config
    });
    let id = pair(&phone, &gateway)
        .destination
        .expect("a destination")
        .gateway_id;
    drain(&phone, at_home());

    // Secrets in a note, and a photograph whose bytes are named for one.
    command(
        &phone,
        "note.create",
        &json!({ "title": TITLE, "body": BODY, "format": "plain" }),
        "note:secret",
    );
    for index in 0..3 {
        let bytes = bytes_of(&format!("{LABEL} {index}"), 1 << 20);
        let staged = stage(&phone, owned("image/heic", &bytes), &bytes);
        add_asset(&phone, &staged, "photo");
    }
    // A gateway that goes away mid-pass: the warn and debug lines of the failure paths.
    gateway.cable().cut_after(1 << 19);
    drain(&phone, quietly());
    gateway.cable().mend();
    drain(&phone, quietly());

    // A refused command and an errored one, each carrying the secrets in its input.
    for (name, input) in [
        (
            "locker.add_item",
            json!({ "item_id": "lk-x", "type": "login", "title": TITLE, "username": LABEL,
                    "password": PASSWORD, "body": BODY }),
        ),
        (
            "note.create",
            json!({ "title": TITLE, "body": BODY, "format": PASSWORD }),
        ),
        (
            "not.a.command",
            json!({ "title": TITLE, "body": BODY, "password": PASSWORD }),
        ),
    ] {
        let _ = phone.command(name, &input, &format!("refused:{name}"));
    }

    fill_with_secrets(&phone, dir.path());
    forget(&phone, &id);
    drop(phone);

    let log = String::from_utf8_lossy(&kept.0.lock().expect("the log lock")).into_owned();
    assert!(
        log.lines().count() > 3,
        "the capture saw the run's own lines, or this proves nothing: {log}"
    );
    for secret in [
        TITLE,
        BODY,
        PASSWORD,
        LABEL,
        FILL_KEY,
        WORDS,
        "abandon abandon",
    ] {
        assert!(!log.contains(secret), "the log holds `{secret}`:\n{log}");
    }
}

fn fill_with_secrets(phone: &centraid_core::Handle, dir: &std::path::Path) {
    use centraid_api_proto::core_v1 as wire;
    use centraid_core::locker_fill::Keep;
    use centraid_core::rooms::RoomCtx as _;
    use wire::locker_fill_request::Kind as Ask;

    phone.locker_unlock().expect("Locker opens");
    let place = Some(wire::LockerFillPlace {
        address: format!("https://{}.example/{BODY}", LABEL.to_lowercase()),
        app_name: TITLE.to_owned(),
        ..Default::default()
    });
    let save = Ask::Save(wire::LockerSaveAsk {
        place: place.clone(),
        username: LABEL.to_owned(),
        password: PASSWORD.to_owned(),
    });
    let fill = Ask::Fill(wire::LockerFillAsk {
        place,
        boxes: vec![
            wire::LockerFillBox::Username as i32,
            wire::LockerFillBox::Password as i32,
        ],
        all: false,
    });
    let copy = centraid_core::locker_fill::copy::InCopy::at(dir.join("locker-fill"));
    let copied = [
        phone.locker_fill().expect("a vault"),
        centraid_core::locker_fill::Desk::over(std::sync::Arc::clone(&copy)),
    ];
    for desk in copied {
        assert!(
            phone
                .call(&wire::Request {
                    kind: Some(wire::request::Kind::LockerFill(wire::LockerFillRequest {
                        kind: Some(Ask::Copy(wire::LockerFillCopy {
                            key: FILL_KEY.as_bytes().to_vec(),
                            off: false,
                        })),
                    })),
                })
                .is_ok()
        );
        let id = desk.start(&save).expect("starts").expect("is allowed");
        assert!(desk.save(&id, &Keep::Decide).is_err());
        copy.take_key(FILL_KEY.as_bytes());
        desk.open(&id).expect("opens");
        desk.save(&id, &Keep::AsNew).expect("kept");
        let id = desk.start(&fill).expect("starts").expect("is allowed");
        copy.take_key(FILL_KEY.as_bytes());
        desk.open(&id).expect("opens");
        let login = desk.logins(&id).expect("listed").here[0].item_id.clone();
        desk.fill(&id, &login, false).expect("filled");
        assert!(
            desk.start(&Ask::Save(wire::LockerSaveAsk {
                password: PASSWORD.to_owned(),
                username: LABEL.to_owned(),
                ..Default::default()
            }))
            .is_err()
        );
        let _ = phone.call(&wire::Request {
            kind: Some(wire::request::Kind::LockerFill(wire::LockerFillRequest {
                kind: Some(save.clone()),
            })),
        });
    }
}
