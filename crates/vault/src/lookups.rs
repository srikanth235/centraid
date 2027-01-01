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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChatMetric {
    pub code: &'static str,
    pub unit: &'static str,
    pub timed: bool,
}

impl ChatMetric {
    #[must_use]
    pub fn additive(self) -> bool {
        !self.timed && matches!(self.unit, "count" | "min" | "hr" | "m" | "ml" | "kcal")
    }

    #[must_use]
    pub fn display_unit(self) -> &'static str {
        match self.code {
            "steps" => "steps",
            "flights_climbed" => "flights",
            _ => self.unit,
        }
    }
}

macro_rules! chat_metrics {
    ($count:literal; $(($code:literal, $unit:literal, $timed:literal),)+) => {
        pub const CHAT_HEALTH_METRICS: [&str; $count] = [$($code,)+];

        #[must_use]
        pub fn chat_metric(code: &str) -> Option<super::ChatMetric> {
            match code {
                $($code => Some(super::ChatMetric {code: $code, unit: $unit, timed: $timed}),)+
                _ => None,
            }
        }
    };
}

mod generated;
pub use generated::*;

macro_rules! input_statuses {
    ($status:ident, [$($input:ident),+], [$($stored:ident),+]) => {{
        let mut choices = [""; [$($status::$input),+].len()];
        let mut index = 0;
        let mut count = 0;
        while index < $status::ALL.len() {
            let status = $status::ALL[index];
            match status {
                $($status::$input)|+ => {
                    choices[count] = status.as_str();
                    count += 1;
                }
                $($status::$stored)|+ => {}
            }
            index += 1;
        }
        choices
    }};
}

pub const TXN_INPUT_STATUS: [&str; 2] = input_statuses!(TxnStatus, [Pending, Posted], [Reconciled]);
pub const GUEST_RESPONSE: [&str; 3] =
    input_statuses!(GuestStatus, [Accepted, Declined, Tentative], [NeedsAction]);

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
