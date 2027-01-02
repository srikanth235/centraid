//! THE OUTBOX REPLAY (app-plane §9, D7): a shell writes a button press to its outbox before it
//! dismisses the banner and sends it again, with the same id and key, until the core says it is
//! settled. Done is `task.complete`, or a medicine's dose taken; Skip is that dose skipped; a
//! snooze is `alert.snooze` of that one alert, to the moment its choice gives when counted from the
//! press. The commands are idempotent, and a press already run under its id is reported as such and
//! not run again, so a replay after a crash changes nothing.

use centraid_api_proto::core_v1 as wire;
use centraid_vault::alerts;
use centraid_vault::clock::format_iso_ms;
use centraid_vault::time::FireZone;
use serde_json::{Value, json};

use super::desired::CYCLE;
use super::snooze::Choice;
use crate::device::{Checked, DeviceStore, StoreError};

const LEDGER_KEY: &str = "notify.applied";
const LEDGER_MOST: usize = 200;

/// What running one command came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ran {
    Done,
    /// The vault declined, in its own sentence: the item is gone or no longer open.
    Declined(String),
}

pub trait Runner {
    /// # Errors
    /// A failure that is not the vault's refusal; the press stays for the next launch.
    fn run(&self, name: &str, input: &Value, invoke_key: &str) -> Result<Ran, String>;

    /// Moves the cycle's alert, which is no row a command could name.
    ///
    /// # Errors
    /// A failure to keep it; the press stays for the next launch.
    fn snooze_cycle(&self, until_ms: i64) -> Result<Ran, String>;
}

/// The ids of the presses already run.
pub trait Ledger {
    fn has(&self, id: &str) -> Result<bool, StoreError>;
    fn keep(&self, id: &str) -> Result<(), StoreError>;
}

#[derive(Default)]
pub struct MemoryLedger(std::sync::Mutex<Vec<String>>);

impl Ledger for MemoryLedger {
    fn has(&self, id: &str) -> Result<bool, StoreError> {
        Ok(self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .any(|seen| seen == id))
    }

    fn keep(&self, id: &str) -> Result<(), StoreError> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(id.to_owned());
        Ok(())
    }
}

pub struct DeviceLedger<'a, S: DeviceStore>(pub &'a Checked<S>);

#[derive(serde::Deserialize)]
struct Applied {
    v: u8,
    ids: Vec<String>,
}

impl<S: DeviceStore> DeviceLedger<'_, S> {
    fn ids(&self) -> Result<Vec<String>, StoreError> {
        let Some(text) = self.0.get(LEDGER_KEY)? else {
            return Ok(Vec::new());
        };
        match serde_json::from_str(&text) {
            Ok(Applied { v: 1, ids }) => Ok(ids),
            _ => Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "invalid notification ledger",
            )
            .into()),
        }
    }
}

impl<S: DeviceStore> Ledger for DeviceLedger<'_, S> {
    fn has(&self, id: &str) -> Result<bool, StoreError> {
        Ok(self.ids()?.iter().any(|seen| seen == id))
    }

    fn keep(&self, id: &str) -> Result<(), StoreError> {
        let mut ids = self.ids()?;
        ids.push(id.to_owned());
        let from = ids.len().saturating_sub(LEDGER_MOST);
        self.0.put(
            LEDGER_KEY,
            &json!({ "v": 1, "ids": &ids[from..] }).to_string(),
        )
    }
}

fn result(
    press: &wire::NotifyPress,
    outcome: wire::NotifyPressOutcome,
    sentence: &str,
) -> wire::NotifyPressResult {
    wire::NotifyPressResult {
        id: press.id.clone(),
        outcome: outcome as i32,
        sentence: sentence.to_owned(),
        owner_vault_id: press.owner_vault_id.clone(),
    }
}

/// Run each press once. A snooze that names a time of day is read in `zone`.
pub fn replay(
    presses: &[wire::NotifyPress],
    active_vault_id: &str,
    now_ms: i64,
    zone: &str,
    runner: &dyn Runner,
    ledger: &dyn Ledger,
) -> Vec<wire::NotifyPressResult> {
    use wire::NotifyPressOutcome as O;
    let zone = FireZone::named(zone).or_else(|_| FireZone::named("UTC"));
    presses
        .iter()
        .map(|press| {
            if press.owner_vault_id.is_empty() || press.owner_vault_id != active_vault_id {
                return result(press, O::WrongVault, "");
            }
            match ledger.has(&press.id) {
                Ok(true) => return result(press, O::Already, ""),
                Ok(false) => {}
                Err(_) => return result(press, O::Refused, ""),
            }
            let settle = |outcome, sentence: &str| {
                if ledger.keep(&press.id).is_ok() {
                    result(press, outcome, sentence)
                } else {
                    result(press, O::Refused, "")
                }
            };
            let key = if press.key.is_empty() {
                &press.id
            } else {
                &press.key
            };
            let dose = alerts::named(&press.reminder_id).1;
            let ran = match (wire::NotificationVerb::try_from(press.verb), dose) {
                (
                    Ok(verb @ (wire::NotificationVerb::Done | wire::NotificationVerb::Skip)),
                    Some((day, slot)),
                ) => {
                    let status = if verb == wire::NotificationVerb::Done {
                        "taken"
                    } else {
                        "skipped"
                    };
                    let at = format_iso_ms(press.at_ms);
                    let dose = json!({ "day": day, "slot": slot, "status": status, "at": at });
                    runner.run(
                        "medicine.record",
                        &json!({ "id": press.entity_id, "dose": dose }),
                        key,
                    )
                }
                (Ok(wire::NotificationVerb::Done), None) => {
                    runner.run("task.complete", &json!({ "id": press.entity_id }), key)
                }
                (Ok(wire::NotificationVerb::Snooze), _) => {
                    let until = Choice::of(&press.snooze)
                        .zip(zone.as_ref().ok())
                        .and_then(|(choice, zone)| choice.until(press.at_ms, zone))
                        .filter(|until| *until > now_ms);
                    let Some(until) = until else {
                        return settle(O::Expired, "");
                    };
                    if press.reminder_id == CYCLE {
                        return match runner.snooze_cycle(until) {
                            Ok(Ran::Done) => settle(O::Applied, ""),
                            Ok(Ran::Declined(sentence)) => settle(O::Expired, &sentence),
                            Err(sentence) => result(press, O::Refused, &sentence),
                        };
                    }
                    let input = json!({
                        "entity_id": press.entity_id,
                        "reminder_id": press.reminder_id,
                        "until": format_iso_ms(until),
                    });
                    runner.run("alert.snooze", &input, key)
                }
                (Ok(wire::NotificationVerb::Open | wire::NotificationVerb::SnoozeMore), _) => {
                    Ok(Ran::Done)
                }
                _ => Ok(Ran::Declined(
                    crate::words::notify_invalid_button().to_owned(),
                )),
            };
            match ran {
                Ok(Ran::Done) => settle(O::Applied, ""),
                Ok(Ran::Declined(sentence)) => settle(O::Expired, &sentence),
                Err(sentence) => result(press, O::Refused, &sentence),
            }
        })
        .collect()
}
