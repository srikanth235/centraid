//! THE CORE'S DOOR FOR THE NATIVE TOOL RUNTIME (#1088, R-1088-10).
//!
//! `centraid_assist::native` reaches a vault only through a
//! [`Door`](centraid_assist::native::Door). The harness's door opens a vault
//! FILE of its own. This one is the phone's: it reaches the vault the core
//! already holds open, through the very paths a screen uses, and never opens it
//! a second time.
//!
//! | The runtime asks | The door answers through |
//! |---|---|
//! | `table` | [`VaultDoor`], the page door every app query reads through (`Vault::keyset_page`) |
//! | `search` | the FTS door over the vault's read connection, as a screen's search does |
//! | `act` | refused: a write is a confirmed card's, keyed (below) |
//! | `mint_id`, `now_ms` | the vault's own id source and clock |
//! | `act_keyed` | [`crate::act::act`], THE ONE WRITE a screen's `Act` request takes: the manifest's input schema, the frozen-vault check, the Locker seal, the change feed and the durable key are all there (#1135) |
//!
//! # A SEALED VALUE IS A CHANNEL THIS DOOR KEEPS CLOSED (#1135)
//!
//! The chat is the member's principal: the door runs every command as the owner device and the
//! vault withholds nothing from it. What it never does is let a sealed plaintext reach the
//! runtime. A sealed column is read as a presence bit (the runtime's world asks for `IS NOT NULL`),
//! no door method returns a sealed cell, and a secret the member typed in chat arrives in the input
//! of `locker.add_item` / `locker.edit_item` and is sealed in [`crate::api::command`], which
//! [`crate::act::act`] runs, before the vault sees it. A shut Locker answers [`Door::locked_for`] first, so a confirm stops before it
//! runs a step and the card waits for the unlock.
//!
//! # THE DOOR OUTLIVES A CALL, THE LOCK DOES NOT
//!
//! A native session lives as long as its chat, so its door cannot borrow the
//! [`Handle`](crate::Handle) for the length of a call.
//! It holds clones of the handle's own `Arc<Mutex<Option<Vault>>>`, registry and
//! event queue instead, and takes the vault lock for exactly one query or one
//! command, as every other path in the core does. A turn that waits on the model
//! for seconds holds nothing a screen needs.
//!
//! # WRITES ARE A CONFIRMED CARD'S, KEYED
//!
//! A write the model makes parks behind a confirm card (R-1088-2), so the runtime reaches
//! [`Door::act_keyed`] only when the member taps, once per step, under `<pending id>:<step>`. That
//! is the one way this door writes. A bare [`Door::act`] is refused: nothing legitimate on the
//! phone issues one, so a path around the card finds a closed door and the vault untouched.
//!
//! THE KEY IS THE VAULT'S, NOT THE DOOR'S: `act` records it in the `action_key` row of the commit it
//! names, so a confirm delivered twice writes once, across a restart too. The door keeps no
//! memory of keys of its own.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use centraid_api_proto::core_v1 as wire;
use centraid_assist::native::door::{
    AtomicDone, AtomicFailure, AtomicPlan, AtomicStep, DocumentDetail, Inverse, Window, WindowQuery,
};
use centraid_assist::native::{Call, Door, Ran};
use centraid_domain::page::PageRequest;
use centraid_domain::reads::{FanOutBound, PageDoor as _, read_pages};
use centraid_domain::row::Row;
use centraid_domain::statement::{PageBindValue, PageOrder, PageQuery};
use centraid_search::Target;
use centraid_vault::commands::Registry;
use centraid_vault::{Principal, Vault};
use serde_json::Value;

use crate::app_query::VaultDoor;
use crate::events::{ChangeFeed, EventQueue};

/// Why a bare `run` is refused: a write is made by confirming a card, and only that.
pub const WRITES_OFF: &str = "the chat writes only through a confirmed card";

/// The predicate [`WRITES_OFF`] rides under. `authority`, the id the runtime already reads as "this
/// caller may not", so it never mistakes the refusal for a rule of the vault it could ask the
/// member about (`Session::refusal`).
pub const WRITES_OFF_PREDICATE: &str = "authority";

/// The page ceiling of one table read, as the harness's door and the app
/// queries state it: 500 rows a page, 200 pages.
const PAGE_ROWS: usize = 500;
const FAN_OUT_PAGES: usize = 200;
const MAX_ATOMIC_STEPS: usize = 512;

fn atomic_abort() -> centraid_vault::VaultError {
    centraid_vault::VaultError::InvalidInput {
        name: "assist.atomic.abort".to_owned(),
        detail: "the confirmed turn was rolled back".to_owned(),
    }
}

fn needs_owner_confirmation(call: &Call) -> bool {
    let mut matching = centraid_domain::ACTIONS
        .iter()
        .filter(|action| action.command == call.command);
    if !call.action.is_empty() {
        return matching
            .filter(|action| action.name() == call.action)
            .any(|action| action.confirm == centraid_domain::action::Confirm::Owner);
    }
    // The native planner usually carries a bare command, which has no exact action identity. Fail
    // closed if any declaration for that command requires owner confirmation; a safe mixed variant
    // must carry its exact selected ActionDecl name.
    matching.any(|action| action.confirm == centraid_domain::action::Confirm::Owner)
}

/// A native session's way into the open vault. See the module docs.
pub struct CoreDoor {
    vault: Arc<Mutex<Option<Vault>>>,
    registry: Arc<Registry>,
    locker_session: Arc<Mutex<Option<crate::handle::LockerSession>>>,
    events: Arc<EventQueue>,
    owner: Principal,
    /// The backup plane beside the vault file, which remembers a vault that moved.
    plane: crate::phone::Plane,
    calls: AtomicU64,
}

impl CoreDoor {
    pub(crate) fn new(
        vault: Arc<Mutex<Option<Vault>>>,
        registry: Arc<Registry>,
        locker_session: Arc<Mutex<Option<crate::handle::LockerSession>>>,
        events: Arc<EventQueue>,
        owner: Principal,
        plane: crate::phone::Plane,
    ) -> Self {
        Self {
            vault,
            registry,
            locker_session,
            events,
            owner,
            plane,
            calls: AtomicU64::new(0),
        }
    }

    /// Run a body with the vault the handle holds, for one query or one command.
    fn with<T>(&self, body: impl FnOnce(&Vault) -> Result<T, String>) -> Result<T, String> {
        let held = self.vault.lock().unwrap_or_else(PoisonError::into_inner);
        let vault = held
            .as_ref()
            .ok_or_else(|| "this core holds no vault".to_owned())?;
        body(vault)
    }
}

impl Door for CoreDoor {
    fn table(&self, table: &str, columns: &str, sort: &str, pk: &str) -> Result<Vec<Row>, String> {
        self.with(|vault| {
            let door = VaultDoor::new(vault);
            let query = PageQuery::new(
                &format!("assist.native.{table}"),
                columns,
                table,
                PageOrder::asc(sort, pk),
            );
            let rows = read_pages(&door, &query, FanOutBound::new(PAGE_ROWS, FAN_OUT_PAGES));
            // THE VAULT'S OWN WORDS before the kit's: the door keeps the first failure it saw.
            if let Some(failure) = door.take_failure() {
                return Err(format!("reading {table}: {failure}"));
            }
            rows.map_err(|error| format!("reading {table}: {error}"))
        })
    }

    fn table_where(
        &self,
        table: &str,
        columns: &str,
        sort: &str,
        pk: &str,
        predicate: &str,
        binds: &[String],
    ) -> Result<Vec<Row>, String> {
        self.with(|vault| {
            let door = VaultDoor::new(vault);
            let query = PageQuery::new(
                &format!("assist.native.{table}"),
                columns,
                table,
                PageOrder::asc(sort, pk),
            )
            .filter(
                predicate,
                binds.iter().cloned().map(PageBindValue::Text).collect(),
            );
            let rows = read_pages(&door, &query, FanOutBound::new(PAGE_ROWS, FAN_OUT_PAGES));
            if let Some(failure) = door.take_failure() {
                return Err(format!("reading {table}: {failure}"));
            }
            rows.map_err(|error| format!("reading {table}: {error}"))
        })
    }

    fn document_detail(&self, id: &str) -> Result<Option<DocumentDetail>, String> {
        self.with(|vault| {
            vault
                .read(|connection| {
                    let read = || -> Result<Option<DocumentDetail>, String> {
                        let args = centraid_domain::read::Args::new().text("id", id);
                        let docs = centraid_domain::read::door::run_on(
                            connection,
                            &centraid_domain::apps::docs::BY_ID,
                            &args,
                        )
                        .map_err(|error| error.to_string())?;
                        let Some(doc) = docs.rows.into_iter().next() else {
                            return Ok(None);
                        };
                        let head = centraid_domain::read::door::run_on(
                            connection,
                            &centraid_domain::apps::entity::REVISION_HEAD,
                            &centraid_domain::read::Args::new().text("id", id),
                        )
                        .map_err(|error| error.to_string())?
                        .rows
                        .into_iter()
                        .next()
                        .ok_or_else(|| "document revision head is unavailable".to_owned())?;
                        Ok(Some(DocumentDetail {
                            id: doc.id,
                            title: doc.title,
                            blob: doc.blob,
                            media_type: doc.media_type,
                            size: doc.size,
                            body_text: doc.body_text,
                            revision: head.seq,
                        }))
                    };
                    Ok(read())
                })
                .map_err(|error| error.to_string())?
        })
    }

    fn count_kind(&self, query: &centraid_vault::page::KindCount<'_>) -> Result<u64, String> {
        self.with(|vault| {
            let counted = vault
                .count_kind(query)
                .map_err(|error| format!("counting {}: {error}", query.kind))?;
            Ok(u64::try_from(counted).unwrap_or(0))
        })
    }

    fn window(&self, request: &WindowQuery<'_>) -> Result<Window, String> {
        let WindowQuery {
            table,
            columns,
            sort,
            pk,
            predicate,
            binds,
            limit,
            newest_first,
        } = *request;
        self.with(|vault| {
            let door = VaultDoor::new(vault);
            let mut query = PageQuery::new(
                &format!("assist.native.{table}"),
                columns,
                table,
                if newest_first {
                    PageOrder::desc(sort, pk)
                } else {
                    PageOrder::asc(sort, pk)
                },
            );
            if !predicate.is_empty() {
                query = query.filter(
                    predicate,
                    binds.iter().cloned().map(PageBindValue::Text).collect(),
                );
            }
            let mut rows: Vec<Row> = Vec::new();
            let mut after = None;
            // THE WALK STOPS AT `limit + 1` ROWS: the extra one says more were left, and no page
            // past it is read, so the cost follows the limit and not the table.
            while rows.len() <= limit {
                let want = (limit + 1 - rows.len()).min(PAGE_ROWS);
                let request = PageRequest {
                    limit: want,
                    after: after.clone(),
                };
                let page = door.page(&query, &request);
                if let Some(failure) = door.take_failure() {
                    return Err(format!("reading {table}: {failure}"));
                }
                let page = page.map_err(|error| format!("reading {table}: {error}"))?;
                rows.extend(page.rows);
                match page.next {
                    Some(next) => after = Some(next),
                    None => break,
                }
            }
            let more = rows.len() > limit;
            rows.truncate(limit);
            Ok(Window { rows, more })
        })
    }

    fn search(&self, entity: &str, text: &str, limit: usize) -> Result<Vec<Target>, String> {
        self.with(|vault| {
            let answered = vault
                .read(|connection| {
                    use centraid_search::Search as _;
                    Ok(
                        centraid_search::SqliteDoor::open(connection, vault.words()).and_then(
                            |door| {
                                door.query(
                                    &centraid_search::Principal::Owner,
                                    &centraid_search::SearchRequest::new(entity, text, limit),
                                )
                            },
                        ),
                    )
                })
                .map_err(|error| error.to_string())?;
            match answered {
                Ok(answer) => Ok(answer.targets().map(<[_]>::to_vec).unwrap_or_default()),
                // A TEXT WITH NO SEARCHABLE WORD is an answer, as it is on a screen.
                Err(centraid_search::SearchError::NoSearchableWords { .. }) => Ok(Vec::new()),
                Err(other) => Err(other.to_string()),
            }
        })
    }

    fn act(&self, _call: &Call, _input: Value) -> Result<Ran, String> {
        Ok(Ran {
            ok: false,
            output: Value::Null,
            reason: Some(WRITES_OFF.to_owned()),
            predicate: Some(WRITES_OFF_PREDICATE.to_owned()),
            inverse: None,
        })
    }

    fn act_keyed(&self, key: &str, call: &Call, input: Value) -> Result<Ran, String> {
        // Hold the session mutex through the command: background relock cannot
        // clear the key between this check and sealing the input.
        let _locker_session = if call.command.starts_with("locker.") {
            let session = self
                .locker_session
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if session.is_none() {
                return Ok(Ran {
                    ok: false,
                    output: Value::Null,
                    reason: Some(centraid_assist::native_turn::words::say(
                        centraid_assist::native_turn::words::Say::LockerLocked,
                    )),
                    predicate: Some("locker_locked".to_owned()),
                    inverse: None,
                });
            }
            Some(session)
        } else {
            None
        };
        // The chat confirmation card is not an OS owner check. Actions declared
        // with Confirm::Owner stay unavailable here until an authenticated owner
        // result is carried through a separate trusted path.
        if needs_owner_confirmation(call) {
            return Ok(Ran {
                ok: false,
                output: Value::Null,
                reason: Some(centraid_assist::native_turn::words::say(
                    centraid_assist::native_turn::words::Say::OwnerCheck,
                )),
                predicate: Some("owner_check".to_owned()),
                inverse: None,
            });
        }
        let Value::Object(object) = &input else {
            return Err(format!("{}: the input is not an object", call.command));
        };
        let request = wire::ActRequest {
            app: call.app.to_owned(),
            action: call.action.to_owned(),
            input: crate::act::input_to_wire(object),
            invoke_key: key.to_owned(),
            autosave: false,
        };
        let changes = ChangeFeed::new(Arc::clone(&self.events));
        let answer = self.with(|vault| {
            let ctx = crate::act::Ctx {
                vault,
                registry: &self.registry,
                owner: &self.owner,
                changes: &changes,
                plane: &self.plane,
                actor: Some("assist"),
            };
            // A write no manifest action names yet runs as its bare command, keyed the same.
            if call.action.is_empty() {
                crate::act::command_keyed(&ctx, call.command, key, &input)
            } else {
                crate::act::act(&ctx, &request)
            }
            .map_err(|error| format!("{}: {error}", call.command))
        })?;
        Ok(ran_of(&answer, call.app))
    }

    fn act_atomic(&self, plan: &mut dyn AtomicPlan) -> Result<AtomicDone, AtomicFailure> {
        // Lock order matches `act_keyed`: Locker session, then the held vault. Keeping the
        // session guard across the whole transaction prevents background relock from clearing a
        // typed secret between validation and sealing.
        let locker_session = self
            .locker_session
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut failure: Option<AtomicFailure> = None;
        let attempt = self.with(|vault| {
            let changes = ChangeFeed::new(Arc::clone(&self.events));
            let commit = vault.commit(|outer| {
                outer.instant(|| vault.clock().now_text());
                let mut completed = Vec::new();
                let mut index = 0usize;
                loop {
                    let Some(AtomicStep { key, call, input }) = plan.next(&completed) else {
                        break;
                    };
                    if index >= MAX_ATOMIC_STEPS {
                        failure = Some(AtomicFailure {
                            step: index,
                            ran: None,
                            reason: "the confirmed turn exceeds its bounded step limit".to_owned(),
                            locked: false,
                        });
                        return Err(atomic_abort());
                    }
                    if call.command.starts_with("locker.") && locker_session.is_none() {
                        failure = Some(AtomicFailure {
                            step: index,
                            ran: None,
                            reason: centraid_assist::native_turn::words::say(
                                centraid_assist::native_turn::words::Say::LockerLocked,
                            ),
                            locked: true,
                        });
                        return Err(atomic_abort());
                    }
                    if needs_owner_confirmation(&call) {
                        let ran = Ran {
                            ok: false,
                            output: Value::Null,
                            reason: Some(centraid_assist::native_turn::words::say(
                                centraid_assist::native_turn::words::Say::OwnerCheck,
                            )),
                            predicate: Some("owner_check".to_owned()),
                            inverse: None,
                        };
                        failure = Some(AtomicFailure {
                            step: index,
                            reason: ran.reason.clone().unwrap_or_default(),
                            ran: Some(Box::new(ran)),
                            locked: false,
                        });
                        return Err(atomic_abort());
                    }
                    let Value::Object(object) = &input else {
                        failure = Some(AtomicFailure {
                            step: index,
                            ran: None,
                            reason: format!("{}: the input is not an object", call.command),
                            locked: false,
                        });
                        return Err(atomic_abort());
                    };
                    let request = wire::ActRequest {
                        app: call.app.to_owned(),
                        action: call.action.to_owned(),
                        input: crate::act::input_to_wire(object),
                        invoke_key: key.clone(),
                        autosave: false,
                    };
                    let ctx = crate::act::Ctx {
                        vault,
                        registry: &self.registry,
                        owner: &self.owner,
                        changes: &changes,
                        plane: &self.plane,
                        actor: Some("assist"),
                    };
                    let answer = if call.action.is_empty() {
                        crate::act::command_keyed(&ctx, call.command, &key, &input)
                    } else {
                        crate::act::act(&ctx, &request)
                    }
                    .map_err(|error| {
                        failure = Some(AtomicFailure {
                            step: index,
                            ran: None,
                            reason: format!("{}: {error}", call.command),
                            locked: false,
                        });
                        atomic_abort()
                    })?;
                    let mut ran = ran_of(&answer, call.app);
                    if ran.ok
                        && let Err(reason) = bind_task_complete_inverse(&call, &input, &mut ran)
                    {
                        ran.ok = false;
                        ran.reason = Some(reason);
                        ran.predicate = Some("atomic_output_contract".to_owned());
                    }
                    if !ran.ok {
                        failure = Some(AtomicFailure {
                            step: index,
                            reason: ran.reason.clone().unwrap_or_default(),
                            ran: Some(Box::new(ran)),
                            locked: false,
                        });
                        return Err(atomic_abort());
                    }
                    completed.push(ran);
                    index += 1;
                }
                if completed.is_empty() {
                    failure = Some(AtomicFailure {
                        step: 0,
                        ran: None,
                        reason: "the confirmed turn has no writes".to_owned(),
                        locked: false,
                    });
                    return Err(atomic_abort());
                }
                // Inner command calls set the producer/actor for their own handlers. The outer
                // history entry describes the member-confirmed turn, not merely its last step.
                outer.set_producer("assist.confirm");
                outer.set_actor(centraid_vault::history::Actor::Assistant);
                Ok(completed)
            });
            match commit {
                Ok(commit) => {
                    changes.tables_changed(&commit.tables);
                    Ok(AtomicDone {
                        runs: commit.value,
                        tables: commit.tables,
                        settled_entities: commit.settled_entities,
                    })
                }
                Err(error) => Err(failure
                    .as_ref()
                    .map(|failure| failure.reason.clone())
                    .unwrap_or_else(|| error.to_string())),
            }
        });
        attempt.map_err(|reason| {
            failure.unwrap_or(AtomicFailure {
                step: 0,
                ran: None,
                reason,
                locked: false,
            })
        })
    }

    fn locked_for(&self, command: &str, _input: &Value) -> bool {
        command.starts_with("locker.")
            && self
                .locker_session
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .is_none()
    }

    /// The vault's clock is the real one: each write has an instant of its own.
    fn advance(&self) {}

    fn now_ms(&self) -> i64 {
        self.with(|vault| Ok(vault.clock().now_ms()))
            .unwrap_or_default()
    }

    fn mint_id(&self) -> String {
        self.with(|vault| Ok(vault.ids().next()))
            .unwrap_or_else(|_| format!("closed-{}", self.calls.fetch_add(1, Ordering::SeqCst)))
    }
}

/// What the runtime reads of an `act`'s answer. A refusal is a value: the check that failed is the
/// predicate, except the manifest's own input checks, which are the `schema` the runtime reads a
/// call the command rejects as.
fn ran_of(answer: &wire::ActResponse, app: &str) -> Ran {
    if answer.status == wire::ActStatus::Executed as i32 {
        return Ran {
            ok: true,
            output: serde_json::from_slice(&answer.output).unwrap_or(Value::Null),
            reason: None,
            predicate: None,
            inverse: answer.inverse.as_ref().map(|inverse| Inverse {
                app: app.to_owned(),
                wire: prost::Message::encode_to_vec(inverse),
            }),
        };
    }
    let check = answer
        .refusal
        .as_ref()
        .map(|refusal| refusal.check.as_str())
        .unwrap_or_default();
    Ran {
        ok: false,
        output: Value::Null,
        reason: Some(answer.reason.clone()),
        predicate: Some(
            match check {
                "input_schema" | "input_decode" | "command_input" => "schema",
                other => other,
            }
            .to_owned(),
        ),
        inverse: None,
    }
}

/// A recurring task completion may create a successor row. Bind that actual successor to the
/// inverse while still inside the successful atomic command boundary, so Undo can reopen the
/// completed source and trash only the successor this command created.
fn bind_task_complete_inverse(call: &Call, input: &Value, ran: &mut Ran) -> Result<(), String> {
    if call.command != "task.complete" {
        return Ok(());
    }
    let id = input
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| "task.complete omitted its source id".to_owned())?;
    let next_id = ran.output.get("next_id").and_then(Value::as_str);
    let next_due = ran.output.get("next_due").and_then(Value::as_str);
    if ran.output.get("next_id").is_some() != ran.output.get("next_due").is_some()
        || next_id.is_some_and(str::is_empty)
        || next_due.is_some_and(str::is_empty)
    {
        return Err("task.complete returned an incomplete successor receipt".to_owned());
    }
    let mut inverse_input = std::collections::HashMap::from([(
        "id".to_owned(),
        wire::Value {
            kind: Some(wire::value::Kind::Text(id.to_owned())),
        },
    )]);
    if let (Some(next_id), Some(next_due)) = (next_id, next_due) {
        inverse_input.insert(
            "next_id".to_owned(),
            wire::Value {
                kind: Some(wire::value::Kind::Text(next_id.to_owned())),
            },
        );
        inverse_input.insert(
            "next_due".to_owned(),
            wire::Value {
                kind: Some(wire::value::Kind::Text(next_due.to_owned())),
            },
        );
    }
    let inverse = wire::ActInverse {
        action: "task.reopen".to_owned(),
        input: inverse_input,
    };
    ran.inverse = Some(Inverse {
        app: call.app.to_owned(),
        wire: prost::Message::encode_to_vec(&inverse),
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    struct FixedAtomicPlan(VecDeque<AtomicStep>);

    impl AtomicPlan for FixedAtomicPlan {
        fn next(&mut self, _completed: &[Ran]) -> Option<AtomicStep> {
            self.0.pop_front()
        }
    }

    #[test]
    fn keyed_door_enforces_locker_owner_and_command_schema_guards() {
        let dir = tempfile::tempdir().expect("temporary vault directory");
        let handle = crate::Core::open(crate::CoreConfig::new(dir.path().join("vault.db")))
            .expect("core opens");
        handle
            .with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .expect("vault is initialized");
        let door = handle.assist_door();

        let typed = Door::act_keyed(
            &door,
            "locker-secret-key",
            &Call::bare("locker.add_item"),
            serde_json::json!({"title":"do-not-echo-this-secret","type":"password"}),
        )
        .expect("locked Locker refusal is an outcome");
        assert!(!typed.ok);
        assert_eq!(typed.predicate.as_deref(), Some("locker_locked"));
        assert!(
            !typed
                .reason
                .unwrap_or_default()
                .contains("do-not-echo-this-secret")
        );

        let owner_only = Door::act_keyed(
            &door,
            "owner-key",
            &Call::bare("txn.export_csv"),
            serde_json::json!({}),
        )
        .expect("owner-only refusal is an outcome");
        assert!(!owner_only.ok);
        assert_eq!(owner_only.predicate.as_deref(), Some("owner_check"));

        let malformed = Door::act_keyed(
            &door,
            "bad-task-key",
            &Call::bare("task.add"),
            serde_json::json!({}),
        )
        .expect("command schema refusal is an outcome");
        assert!(!malformed.ok);
        assert_eq!(malformed.predicate.as_deref(), Some("schema"));

        let added = Door::act_keyed(
            &door,
            "good-task-key",
            &Call::bare("task.add"),
            serde_json::json!({
                "id":"01900000-0000-7000-8000-000000009999",
                "title":"ordinary task"
            }),
        )
        .expect("a non-owner action runs through the vault schema");
        assert!(added.ok, "{:?}", added.reason);
    }

    #[test]
    fn owner_only_commands_are_not_shared_with_non_owner_declarations() {
        use centraid_domain::action::Confirm;

        for owner in centraid_domain::ACTIONS
            .iter()
            .filter(|action| action.confirm == Confirm::Owner)
        {
            assert!(
                centraid_domain::ACTIONS.iter().all(|other| {
                    other.command != owner.command || other.confirm == Confirm::Owner
                }),
                "{} is also declared without owner confirmation",
                owner.command
            );
        }
    }

    #[test]
    fn atomic_door_rolls_back_a_successful_step_when_the_next_step_is_refused() {
        let dir = tempfile::tempdir().expect("temporary vault directory");
        let handle = crate::Core::open(crate::CoreConfig::new(dir.path().join("vault.db")))
            .expect("core opens");
        handle
            .with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .expect("vault is initialized");
        let door = handle.assist_door();
        let task_id = "019a1111-1111-7111-8111-aaaaaaaaaaaa";
        let mut plan = FixedAtomicPlan(VecDeque::from([
            AtomicStep {
                key: "atomic-rollback:first".to_owned(),
                call: Call::bare("task.add"),
                input: serde_json::json!({"id":task_id,"title":"must roll back"}),
            },
            AtomicStep {
                key: "atomic-rollback:second".to_owned(),
                call: Call::bare("txn.export_csv"),
                input: serde_json::json!({}),
            },
        ]));

        let failure = Door::act_atomic(&door, &mut plan)
            .expect_err("owner-gated second step aborts the entire turn");
        assert_eq!(failure.step, 1);
        assert_eq!(
            failure
                .ran
                .as_ref()
                .and_then(|ran| ran.predicate.as_deref()),
            Some("owner_check")
        );
        handle
            .with_vault(|vault| {
                assert!(vault.recall_key("atomic-rollback:first")?.is_none());
                assert!(vault.recall_key("atomic-rollback:second")?.is_none());
                Ok(())
            })
            .expect("rolled-back action keys are absent");
        let rows = centraid_domain::read::Reader::open(dir.path().join("vault.db"))
            .expect("reader opens")
            .run(
                &centraid_domain::apps::reminders::BY_ID,
                &centraid_domain::read::Args::new().text("id", task_id),
            )
            .expect("task query succeeds")
            .rows;
        assert!(rows.is_empty(), "the first step must not survive refusal");
        assert_eq!(
            door.events.depth(),
            0,
            "rolled-back changes are not published"
        );
    }

    #[test]
    fn atomic_door_settles_create_and_edit_of_one_entity_together() {
        let dir = tempfile::tempdir().expect("temporary vault directory");
        let handle = crate::Core::open(crate::CoreConfig::new(dir.path().join("vault.db")))
            .expect("core opens");
        handle
            .with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .expect("vault is initialized");
        let door = handle.assist_door();
        let task_id = "019a1111-1111-7111-8111-bbbbbbbbbbbb";
        let mut plan = FixedAtomicPlan(VecDeque::from([
            AtomicStep {
                key: "atomic-success:first".to_owned(),
                call: Call::bare("task.add"),
                input: serde_json::json!({"id":task_id,"title":"first title"}),
            },
            AtomicStep {
                key: "atomic-success:second".to_owned(),
                call: Call::bare("task.edit"),
                input: serde_json::json!({"id":task_id,"title":"final title"}),
            },
        ]));

        let done =
            Door::act_atomic(&door, &mut plan).expect("both commands share one outer transaction");
        assert_eq!(done.runs.len(), 2);
        assert!(done.runs.iter().all(|run| run.ok));
        assert!(done.tables.iter().any(|table| table == "task"));
        assert!(
            done.settled_entities
                .iter()
                .any(|entity| entity.id == task_id && entity.created)
        );
        handle
            .with_vault(|vault| {
                assert!(vault.recall_key("atomic-success:first")?.is_some());
                assert!(vault.recall_key("atomic-success:second")?.is_some());
                Ok(())
            })
            .expect("both keyed writes commit together");
        let row = centraid_domain::read::Reader::open(dir.path().join("vault.db"))
            .expect("reader opens")
            .run(
                &centraid_domain::apps::reminders::BY_ID,
                &centraid_domain::read::Args::new().text("id", task_id),
            )
            .expect("task query succeeds")
            .rows
            .into_iter()
            .next()
            .expect("created task exists");
        assert_eq!(
            row.title, "final title",
            "second step reads the first step's write"
        );
    }
}
