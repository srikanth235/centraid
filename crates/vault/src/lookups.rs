//! Only a migration may write a lookup. Otherwise an older build could see a new code
//! without a `user_version` change to trigger `DowngradeRefused`. The authorizer is installed
//! after migration and protects every table identified by `cargo xtask lists`.

use rusqlite::Connection;

use crate::error::Result;

macro_rules! codes {
    ($name:ident, $count:literal; $($variant:ident => $code:literal,)+) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum $name { $($variant,)+ }

        impl $name {
            pub const ALL: [Self; $count] = [$(Self::$variant,)+];
            pub const CODES: [&'static str; $count] = [$($code,)+];

            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $code,)+ }
            }

            #[must_use]
            pub fn parse(word: &str) -> Option<Self> {
                match word {
                    $($code => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }
    };
}

mod generated;
pub use generated::*;

pub const REFUSAL: &str = "a lookup table is written only by a migration";

pub(crate) fn install(connection: &mut Connection) -> Result<()> {
    connection.authorizer(Some(|ctx: rusqlite::hooks::AuthContext<'_>| {
        if ctx.database_name == Some("main") {
            let denied = match ctx.action {
                rusqlite::hooks::AuthAction::Insert { table_name }
                | rusqlite::hooks::AuthAction::Update { table_name, .. }
                | rusqlite::hooks::AuthAction::Delete { table_name } => {
                    LOOKUP_TABLES.contains(&table_name)
                }
                _ => false,
            };
            if denied {
                return rusqlite::hooks::Authorization::Deny;
            }
        }
        rusqlite::hooks::Authorization::Allow
    }))?;
    Ok(())
}
