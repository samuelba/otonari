//! The people who listen, and the accounts they listen with.

use serde::{Deserialize, Serialize};

use crate::Volume;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ProfileId(pub String);

/// What clients know about a profile. Logins and account tokens stay in the engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub id: ProfileId,
    pub name: String,
    /// Has an account linked in Sonos, so it can play in rooms.
    pub has_sonos: bool,
    /// Is logged in to Spotify, so it can search and has a library.
    pub has_spotify: bool,
    /// The loudest this profile may play, also for an AI agent.
    pub volume_cap: Option<Volume>,
}
