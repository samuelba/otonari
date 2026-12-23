//! Playing on the computer Otonari runs on. Spotify's own program does that, and somebody has to
//! install and pair it first.

use serde::{Deserialize, Serialize};

use crate::ProfileId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalStage {
    #[default]
    Off,
    Starting,
    NotInstalled,
    /// Spotify gives a key for it to everybody who asks.
    NoKey,
    /// It already runs, and does not let others control it.
    Taken,
    /// Nobody has chosen this computer in their Spotify app yet.
    Unpaired,
    Ready,
    /// Every version ends after some months.
    Expired,
    Failed,
    /// From a newer engine.
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LocalPlayer {
    pub stage: LocalStage,
    /// When the installed version ends, in Unix seconds.
    pub until: Option<u64>,
    /// Whose account it is paired with. `None` when it is nobody's in this household.
    pub profile: Option<ProfileId>,
}
