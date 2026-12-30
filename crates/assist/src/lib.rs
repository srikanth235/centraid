//! `centraid-assist` — the on-device assistant plane (v0).

pub mod ast;
pub mod bundle;
pub mod check;
pub mod escape;
pub mod exec;
pub mod gbnf;
pub mod ground;
pub mod host;
pub mod lex;
pub mod manifest;
pub mod math;
pub mod model;
pub mod parse;
pub mod prompt;
pub mod result;
pub mod schema;
pub mod state;
pub mod suggest;
pub mod temporal;
pub mod turn;
mod turn_eval;
mod turn_guards;
mod turn_input;
mod turn_plan;
mod turn_reads;
mod turn_render;

pub use turn_guards::asks_to_restore;
pub use turn_input::time_in_digits;

mod hashes {
    include!(concat!(env!("OUT_DIR"), "/assist_hashes.rs"));
}
