//! Shared vault fixture for core integration tests (`locker_history_reveal`, `assist_v0`).

use std::sync::Arc;

use centraid_assist::host::ModelHost;
use centraid_assist::model::{BundlePaths, EngineHandle, Model, ModelError, ModelLoader};
use centraid_core::api_proto as wire;
use centraid_core::{Core, CoreConfig, Handle};

pub struct Sample {
    dir: std::path::PathBuf,
    pub handle: Handle,
}

impl Sample {
    pub fn vault_path(&self) -> std::path::PathBuf {
        self.dir.join("vault.db")
    }
}

impl Drop for Sample {
    fn drop(&mut self) {
        self.handle.close();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub const TZ: &str = "UTC";

struct FixedLoader(EngineHandle);

impl ModelLoader for FixedLoader {
    fn load(&self, _paths: &BundlePaths) -> Result<EngineHandle, ModelError> {
        Ok(Arc::clone(&self.0))
    }
}

pub fn sample() -> Sample {
    sample_with(|config| config)
}

pub fn sample_on(day: &str) -> Sample {
    use centraid_vault::clock::{FixedClock, SeededIds, parse_iso_ms};
    let now = parse_iso_ms(&format!("{day}T12:00:00Z")).expect("valid sample day");
    sample_with(|config| {
        config.with_clock(
            Arc::new(FixedClock::at(now)),
            Arc::new(SeededIds::new("chat")),
        )
    })
}

pub fn sample_with_seed(seed: centraid_identity::Seed) -> Sample {
    sample_with(|config| config.with_seed(seed, 0))
}

fn sample_with(configure: impl FnOnce(CoreConfig) -> CoreConfig) -> Sample {
    let dir = centraid_ontology::scratch::scratch_dir();
    std::fs::create_dir_all(&dir).expect("the directory is made");
    let path = dir.join("vault.db");
    let handle = Core::open(configure(CoreConfig::new(&path))).expect("a core opens with create");
    handle
        .open_own_bytes(path.with_extension("bytes"))
        .expect("the byte store opens");
    seed_scenario(&handle);
    Sample { dir, handle }
}

pub fn seed_scenario(handle: &Handle) {
    let answer = handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Found(wire::FoundRequest {
                display_name: "Sample".to_owned(),
                owner_name: "Me".to_owned(),
                content: wire::FoundContent::Unspecified as i32,
            })),
        })
        .expect("the vault founds");
    let Some(wire::response::Kind::Found(_)) = answer.kind else {
        panic!("a found answered {:?}", answer.kind);
    };
    for (n, title) in ["Pay the rates", "Call the plumber", "Book the dentist"]
        .iter()
        .enumerate()
    {
        let ran = handle
            .command(
                "task.add",
                &serde_json::json!({ "title": title }),
                &format!("seed-task-{n}"),
            )
            .expect("a task is added");
        assert_eq!(
            ran.status,
            centraid_core::CommandStatus::Executed,
            "{ran:?}"
        );
    }
    let ran = handle
        .command(
            "document.add",
            &serde_json::json!({ "title": "Trip notes", "body_text": "We are going to Tahoe in June." }),
            "seed-doc",
        )
        .expect("a document is made");
    assert_eq!(
        ran.status,
        centraid_core::CommandStatus::Executed,
        "{ran:?}"
    );
}

impl Sample {
    pub fn dir(&self) -> &std::path::Path {
        &self.dir
    }

    pub fn install(&self, model: Arc<dyn Model>) {
        let host = Arc::new(ModelHost::new(Box::new(FixedLoader(model))));
        let _ = host.load(BundlePaths {
            base_path: self.dir.join("stub.gguf"),
            mmproj_path: None,
            adapter_path: None,
            kv_cache_dir: None,
        });
        self.handle.assist().use_host(host);
    }

    pub fn assist(
        &self,
        kind: wire::assist_request::Kind,
    ) -> Result<wire::AssistResponse, centraid_core::CoreError> {
        let answer = self.handle.call(&wire::Request {
            kind: Some(wire::request::Kind::Assist(wire::AssistRequest {
                kind: Some(kind),
            })),
        })?;
        match answer.kind {
            Some(wire::response::Kind::Assist(assist)) => Ok(assist),
            other => panic!("an assist request answered {other:?}"),
        }
    }

    pub fn start(&self, app: &str) -> u64 {
        match self
            .assist(wire::assist_request::Kind::Start(
                wire::AssistStartRequest {
                    app: app.to_owned(),
                    ..wire::AssistStartRequest::default()
                },
            ))
            .expect("a chat starts")
            .kind
        {
            Some(wire::assist_response::Kind::Started(started)) => started.session_id,
            other => panic!("a start answered {other:?}"),
        }
    }

    pub fn send(&self, session_id: u64, turn_id: u64, text: &str) -> wire::AssistSent {
        match self
            .assist(wire::assist_request::Kind::Send(wire::AssistSendRequest {
                session_id,
                text: text.to_owned(),
                tz: TZ.to_owned(),
                regenerate: false,
                turn_id,
                ..wire::AssistSendRequest::default()
            }))
            .expect("a send answers")
            .kind
        {
            Some(wire::assist_response::Kind::Sent(sent)) => sent,
            other => panic!("a send answered {other:?}"),
        }
    }

    pub fn drain_assist_events(&self) -> Vec<wire::AssistEvent> {
        let mut out = Vec::new();
        while let Ok(Some(event)) = self.handle.next_event(std::time::Duration::from_millis(1)) {
            if let Some(wire::event::Kind::Assist(assist)) = event.kind {
                out.push(assist);
            }
        }
        out
    }
}
