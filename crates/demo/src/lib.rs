//! The demo vault seeder: a world file of dated steps, run as the owner through the vault's typed
//! commands into a fresh vault. `mobile/scripts/demo-vault.sh` drives it.

pub mod blobs;
mod dates;
mod seed;

pub use seed::{DEMO_VAULT_INDEX, DEMO_WORDS, Options, demo_home, demo_seed, seed_with};
