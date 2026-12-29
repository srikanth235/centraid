//! THE NOTIFICATION SERVICE (app-plane §9): one scheduler in the core over the vault's alert
//! index, and the replay of what a notification's buttons did while the app was away. A shell
//! applies the set it is handed, tells the core what the operating system did, and sends each
//! press from its outbox; it decides nothing.

pub mod cycle_alert;
pub mod desired;
mod health;
pub mod outbox;
pub mod rest_timer;
pub mod scheduler;
pub mod snooze;

pub use desired::{
    Desired, Extra, Inputs, Opens, PAYMENT_KIND, Words, categories, category_of, id_of,
};
pub use outbox::{DeviceLedger, Ledger, MemoryLedger, Ran, Runner, replay};
pub use scheduler::{Offer, Said, Scheduler, watches};

pub mod service;
pub use service::Service;

/// Whether a write of this device key can move the set.
#[must_use]
pub fn owns(key: &str) -> bool {
    [
        snooze::KEY.to_owned(),
        cycle_alert::key(""),
        rest_timer::key(""),
    ]
    .iter()
    .any(|own| key.starts_with(own.as_str()))
}
