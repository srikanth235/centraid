//! The native tool runtime: the flat tool surface a small on-device model
//! drives over a vault (`crates/assist/docs/SPEC.md`).
//!
//! Eight tools (`find`, `compute`, `create`, `edit`, `do`, `answer`, `ask`,
//! `decline`; #1166), one metadata table they are all generated from, a date
//! expression evaluator the model writes typed expressions for, observations,
//! the system prompt, and the typed commands a write goes through.
//! The runtime reads the person's message in a few named places only: to retrieve the
//! pre-grounding rows, to list the resolution of its date phrases (`phrases::dates_line`), to
//! repair a stated date (`ground`), to pick the row in focus and to check a pick for ambiguity
//! (`session`, `act`), to read the plain yes that confirms a write over the cap (`act`), to read a retraction that
//! ends the turn (`phrases::is_retraction`), and to
//! fill a slot a read leaves out from a few words the SPEC names (`ground::Defaults`). It
//! never writes SQL and holds no vault: it reaches one only through a [`Door`] (`door`), whose
//! reads are the app kit's paged reads and whose writes are typed commands. The harness opens a
//! vault file behind a `Door` (`centraid_nativetools::vaultio`); the phone's core implements one.
//!
//! `compile` turns the slots of a v3 trace into the call the runtime executes (`compile`), and
//! `think` is the same compile step with no vault, reading a think's text (the decoder's and the
//! data builders' compiler, and the v3.1 to v4 rewrite of a think).
//!
//! A Locker item is a row like any other (found, read and acted on), and a sealed value is a channel
//! the runtime keeps closed, in the harness exactly as on the phone (#1135): its sealed cells are a
//! presence bit, a call that would show or set one ends the turn in a card the member completes in
//! Locker (`member`), and a secret the member typed is sealed by the door when its card is confirmed.
//!
//! The trainer drives this runtime through the `nativetools` binary (`crates/nativetools`, JSON
//! lines), which also seeds worlds and writes the export; the phone links it from here.

pub mod act;
pub(crate) mod act_health_create;
mod block;
pub mod compile;
mod compose;
pub mod dates;
mod dates_ctx;
pub mod door;
mod failsoft;
mod follow;
pub mod grammar;
pub mod ground;
pub mod identity;
pub mod legacy;
pub mod member;
pub mod meta;
mod normalize;
pub mod nums;
pub mod park;
pub(crate) mod park_document;
pub(crate) mod park_entity_trash;
pub mod park_health;
pub(crate) mod park_history;
pub(crate) mod park_locker;
pub(crate) mod park_money;
pub(crate) mod park_people_log;
pub(crate) mod park_person_list;
pub mod park_places;
pub mod park_structural;
pub(crate) mod park_transfer;
pub mod parse;
pub mod phrases;
pub mod prompt;
mod recover;
pub mod render;
pub mod resolve;
pub mod search;
pub mod session;
pub mod step;
pub mod think;
pub mod trace;
pub mod transcript;
pub mod values;
pub mod whr;
pub mod world;

pub use door::{Call, Door, Ran};
pub use session::{Flags, Session};
