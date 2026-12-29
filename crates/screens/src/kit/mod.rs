//! What every app's screens share: civil time in words, the three states of a
//! read, the write helper, search's Ask row. An app's screens import from here
//! and never restate a law (#1135).

pub mod civil;
pub mod money;
pub mod owner;
pub mod password;
pub mod permission;
pub mod quantity;
pub mod read;
pub mod rich_text;
pub mod text_diff;
pub mod typed;
pub mod zones;
