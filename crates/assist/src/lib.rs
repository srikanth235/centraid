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

mod hashes {
    include!(concat!(env!("OUT_DIR"), "/assist_hashes.rs"));
}
