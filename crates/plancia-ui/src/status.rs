//! One vocabulary for state.
//!
//! Every screen shows phase, health, sync and connection state through the
//! same six values, so green always means the same thing. The application
//! maps its own states onto a [`Status`] and supplies the label.

use crate::theme::ColorToken;

/// How something is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Status {
    /// Working as intended: Connected, Running, Ready, Healthy, Synced, Active.
    Ok,
    /// On its way to a settled state: Connecting, Pending, Progressing, Terminating.
    Progress,
    /// Works, but needs attention: Degraded, OutOfSync, restarts.
    Warning,
    /// Not working: Failed, CrashLoopBackOff, unreachable.
    Error,
    /// Off on purpose: Disconnected, Suspended, Completed, scaled to zero.
    Inactive,
    /// State cannot be determined.
    Unknown,
}

impl Status {
    pub const ALL: [Status; 6] =
        [Status::Ok, Status::Progress, Status::Warning, Status::Error, Status::Inactive, Status::Unknown];

    /// The colour of the status dot.
    pub const fn token(self) -> ColorToken {
        match self {
            Status::Ok => ColorToken::Success,
            Status::Progress => ColorToken::Info,
            Status::Warning => ColorToken::WarningText,
            Status::Error => ColorToken::Danger,
            Status::Inactive | Status::Unknown => ColorToken::TextMuted,
        }
    }

    /// A generic label, for when the caller has no more specific word.
    pub const fn label(self) -> &'static str {
        match self {
            Status::Ok => "OK",
            Status::Progress => "In progress",
            Status::Warning => "Warning",
            Status::Error => "Error",
            Status::Inactive => "Inactive",
            Status::Unknown => "Unknown",
        }
    }

    /// The worse of two states, for rolling children up into a parent:
    /// Error, then Warning, Progress, Unknown, Ok, Inactive.
    pub fn worst(self, other: Status) -> Status {
        if self.severity() >= other.severity() { self } else { other }
    }

    const fn severity(self) -> u8 {
        match self {
            Status::Error => 5,
            Status::Warning => 4,
            Status::Progress => 3,
            Status::Unknown => 2,
            Status::Ok => 1,
            Status::Inactive => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worst_picks_the_more_severe_state() {
        assert_eq!(Status::Ok.worst(Status::Error), Status::Error);
        assert_eq!(Status::Warning.worst(Status::Progress), Status::Warning);
        assert_eq!(Status::Inactive.worst(Status::Ok), Status::Ok);
        assert_eq!(Status::ALL.into_iter().fold(Status::Inactive, Status::worst), Status::Error);
    }
}
