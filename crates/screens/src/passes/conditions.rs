//! WHY A PASS RUNS, AND UNDER WHAT CONDITIONS (#1080; `DrainRequest`).
//!
//! Every trigger names a [`Reason`], so a pass is never anonymous and
//! `wants_snapshot` and `asked` are decided by the reason rather than by each
//! caller. [`Conditions::request`] is **the one place an unknown platform
//! reading becomes the expensive answer**.

use centraid_api_proto::core_v1 as wire;

use super::rule::Rules;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Reason {
    SessionOpened,
    BecameActive,
    AfterCommit,
    AfterImport,
    /// The network changed.
    Connectivity,
    /// The wait after something that did not answer is over.
    Retry,
    Scheduled,
    BackUpNow,
    EnteredBackground,
    Restored,
    Paired,
    /// The member changed what is backed up, or over which network.
    RuleChanged,
}

impl Reason {
    pub const ALL: [Self; 12] = [
        Self::SessionOpened,
        Self::BecameActive,
        Self::AfterCommit,
        Self::AfterImport,
        Self::Connectivity,
        Self::Retry,
        Self::Scheduled,
        Self::BackUpNow,
        Self::EnteredBackground,
        Self::Restored,
        Self::Paired,
        Self::RuleChanged,
    ];

    #[must_use]
    pub fn wants_snapshot(self) -> bool {
        matches!(
            self,
            Self::AfterCommit
                | Self::AfterImport
                | Self::BackUpNow
                | Self::EnteredBackground
                | Self::Restored
                | Self::Paired
        )
    }

    /// Whether a gateway that did not answer a moment ago is tried again at once.
    #[must_use]
    pub fn reaches_now(self) -> bool {
        matches!(
            self,
            Self::BecameActive
                | Self::Connectivity
                | Self::Scheduled
                | Self::BackUpNow
                | Self::Restored
                | Self::Paired
                | Self::RuleChanged
        )
    }

    /// The member tapped "Back up now" for this pass.
    #[must_use]
    pub fn asked(self) -> bool {
        self == Self::BackUpNow
    }
}

/// What the platform last said about the radio and the charger. `None` is "the
/// platform would not say".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Link {
    pub online: bool,
    pub metered: Option<bool>,
    pub charging: Option<bool>,
}

impl Link {
    /// Before the shell has reported anything: nobody vouched for the link.
    pub const UNKNOWN: Self = Self {
        online: false,
        metered: None,
        charging: None,
    };

    #[must_use]
    pub fn of(fact: &wire::LinkChanged) -> Self {
        Self {
            online: fact.online,
            metered: fact.metered_known.then_some(fact.metered),
            charging: fact.charging_known.then_some(fact.charging),
        }
    }
}

/// The member's rule and the platform's reading, read before EVERY pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Conditions {
    pub rules: Rules,
    pub link: Link,
}

impl Conditions {
    #[must_use]
    pub fn check_request(&self) -> wire::CheckBackupRequest {
        wire::CheckBackupRequest {
            rule: self.rules.rule.wire() as i32,
            metered: self.link.metered.unwrap_or(true),
            exclude_videos: !self.rules.include_videos,
            ..Default::default()
        }
    }

    /// The request this pass carries. **Null becomes the expensive answer**:
    /// metered, and not charging (`phone.proto`'s own defaults for an unknown
    /// link). A guess wrong towards cheap spends a member's data plan; a guess
    /// wrong towards expensive delays a photograph.
    #[must_use]
    pub fn request(&self, deadline_ms: u64, reason: Reason) -> wire::DrainRequest {
        wire::DrainRequest {
            deadline_ms,
            rule: self.rules.rule.wire() as i32,
            metered: self.link.metered.unwrap_or(true),
            charging: self.link.charging.unwrap_or(false),
            wants_snapshot: reason.wants_snapshot(),
            records_only: false,
            // THE WIRE CARRIES THE NEGATION (A3), so proto3's zero value is the
            // complete backup.
            exclude_videos: !self.rules.include_videos,
            // THE MEMBER'S TAP AND NOTHING ELSE (#1080 A24).
            asked: reason.asked(),
            reach_now: reason.reaches_now(),
        }
    }
}
