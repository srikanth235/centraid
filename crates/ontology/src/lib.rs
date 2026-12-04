//! The schema authority: open a vault file, know its shape, render its DDL.
//!
//! This crate is deliberately narrow ([#1020](https://github.com/srikanth235/centraid/issues/1020),
//! [#1135](https://github.com/srikanth235/centraid/issues/1135)). It opens a
//! file and renders its DDL as the committed fixture. The model itself, with
//! its kinds, relations and registries, is `crates/vault`'s baseline; there is
//! no second copy of it here. The other thing it holds is [`text`]: the fold
//! and tokenizer of the vault's search index, which the vault, app kit and
//! search door all need to agree on.

#![forbid(unsafe_code)]

pub mod ddl;
pub mod error;
pub mod jsvalue;
pub mod scratch;
pub mod text;
pub mod vault;

pub use ddl::{DDL_FIXTURE_HEADER, ddl_fixture, render_ddl, render_ddl_objects};
pub use error::{OntologyError, Result};
pub use vault::{ONTOLOGY_VERSION, SchemaObject, Vault, schema_objects_of};

pub mod money;

pub mod strings;
