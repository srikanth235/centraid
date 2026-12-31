//! The vault's record views and the commands available to the assistant.

mod model;
mod write;

pub use model::{ColType, ColumnDef, KindField, KindSchema, TableDef, kinds};
pub use write::{
    ArgumentRule, WriteAction, WriteField, accepts_interval, argument_rule, field_priority_rank,
    write_field, write_fields, writes,
};

pub use centraid_vault::lookups::{CHAT_HEALTH_METRICS, ChatMetric, chat_metric};
pub use centraid_vault::views::{
    ColumnSource, FilterOps, Group, KINDS, OrderKey, ReadScope, Source, View as ChatKind,
    ViewField as ChatField, ViewLink as ChatLink,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnumCue {
    pub value: &'static str,
    pub cues: &'static [&'static str],
}

pub const ENUM_CUES: &[(&str, &str, &[EnumCue])] = &[
    (
        "touch",
        "kind",
        &[
            EnumCue {
                value: "met-up",
                cues: &["coffee", "lunch", "dinner", "met"],
            },
            EnumCue {
                value: "call",
                cues: &["called", "phone", "spoke"],
            },
            EnumCue {
                value: "message",
                cues: &["texted", "dm", "emailed"],
            },
            EnumCue {
                value: "video",
                cues: &["zoom", "facetime", "video"],
            },
        ],
    ),
    (
        "task",
        "status",
        &[
            EnumCue {
                value: "open",
                cues: &["todo", "pending", "remaining"],
            },
            EnumCue {
                value: "done",
                cues: &["done", "finished", "checked"],
            },
            EnumCue {
                value: "cancelled",
                cues: &["dropped", "skipped"],
            },
        ],
    ),
    (
        "event",
        "status",
        &[
            EnumCue {
                value: "confirmed",
                cues: &["scheduled"],
            },
            EnumCue {
                value: "tentative",
                cues: &["maybe", "hold"],
            },
            EnumCue {
                value: "cancelled",
                cues: &["called off", "canceled"],
            },
        ],
    ),
    (
        "transaction",
        "flow",
        &[
            EnumCue {
                value: "in",
                cues: &["earned", "salary", "received"],
            },
            EnumCue {
                value: "out",
                cues: &["spent", "paid", "bought"],
            },
        ],
    ),
    (
        "flag",
        "flag",
        &[
            EnumCue {
                value: "starred",
                cues: &["star", "favorite"],
            },
            EnumCue {
                value: "archived",
                cues: &["archive", "hide"],
            },
        ],
    ),
];

#[must_use]
pub fn enum_cues_for(kind: &str, field: &str) -> &'static [EnumCue] {
    ENUM_CUES
        .iter()
        .find(|(k, f, _)| *k == kind && *f == field)
        .map_or(&[], |(_, _, cues)| *cues)
}
