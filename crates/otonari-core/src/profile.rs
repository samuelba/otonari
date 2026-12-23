//! The people who listen, and the accounts they listen with.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::Volume;

const MAX_LENGTH: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("a profile ID has 1 to {MAX_LENGTH} lowercase letters, digits and dashes")]
pub struct InvalidProfileId;

/// Safe to use as a file name.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ProfileId(String);

impl ProfileId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ProfileId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for ProfileId {
    type Err = InvalidProfileId;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let valid = (1..=MAX_LENGTH).contains(&text.len())
            && text
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
        if valid {
            Ok(Self(text.to_owned()))
        } else {
            Err(InvalidProfileId)
        }
    }
}

impl TryFrom<String> for ProfileId {
    type Error = InvalidProfileId;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<ProfileId> for String {
    fn from(id: ProfileId) -> Self {
        id.0
    }
}

/// What clients know about a profile. Logins and account tokens stay in the engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub id: ProfileId,
    pub name: String,
    /// Has an account linked in Sonos, so it can play in rooms.
    pub has_sonos: bool,
    /// Is logged in to Spotify, so it can search and has a library.
    pub has_spotify: bool,
    /// When that login ends, in Unix seconds. Spotify ends every login after 180 days.
    #[serde(default)]
    pub login_until: Option<u64>,
    /// The loudest this profile may play, also for an AI agent.
    pub volume_cap: Option<Volume>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_safe_file_names() {
        assert_eq!("kids-2".parse::<ProfileId>().unwrap().as_str(), "kids-2");
        for text in ["", "..", "a/b", "Kids", "a b", &"a".repeat(33)] {
            assert_eq!(text.parse::<ProfileId>(), Err(InvalidProfileId), "{text}");
        }
        assert!(serde_json::from_str::<ProfileId>("\"../x\"").is_err());
    }
}
