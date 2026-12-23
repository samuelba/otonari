//! Where music plays: this computer, a Sonos room or a Spotify Connect device.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::{Playback, ProfileId, Volume};

const MAX_LENGTH: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown output {0:?}")]
pub struct InvalidOutputId(String);

impl InvalidOutputId {
    fn new(text: &str) -> Self {
        Self(text.chars().take(100).collect())
    }
}

/// A speaker's or device's own ID. Safe to put into XML and URLs.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DeviceId(String);

impl DeviceId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for DeviceId {
    type Err = InvalidOutputId;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let valid = (1..=MAX_LENGTH).contains(&text.len())
            && text
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'));
        if valid {
            Ok(Self(text.to_owned()))
        } else {
            Err(InvalidOutputId::new(text))
        }
    }
}

/// Written as `local`, `sonos:<id>` or `connect:<id>`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum OutputId {
    Local,
    Sonos(DeviceId),
    Connect(DeviceId),
}

impl fmt::Display for OutputId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Local => f.write_str("local"),
            Self::Sonos(id) => write!(f, "sonos:{}", id.as_str()),
            Self::Connect(id) => write!(f, "connect:{}", id.as_str()),
        }
    }
}

impl FromStr for OutputId {
    type Err = InvalidOutputId;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text.split_once(':') {
            None if text == "local" => Ok(Self::Local),
            Some(("sonos", id)) => id.parse().map(Self::Sonos),
            Some(("connect", id)) => id.parse().map(Self::Connect),
            _ => Err(InvalidOutputId::new(text)),
        }
    }
}

impl TryFrom<String> for OutputId {
    type Error = InvalidOutputId;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<OutputId> for String {
    fn from(id: OutputId) -> Self {
        id.to_string()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Output {
    pub id: OutputId,
    pub name: String,
    pub volume: Volume,
    pub muted: bool,
    /// The room this one is grouped under. `None` when it leads or plays alone. Read it through
    /// [`State::leader`](crate::State::leader): rooms are reported one by one, so it can point to a
    /// room that is not known yet.
    pub follows: Option<OutputId>,
    /// Whose account plays here unless told otherwise.
    pub default_profile: Option<ProfileId>,
    pub playback: Playback,
}

impl Output {
    pub fn new(id: OutputId, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            volume: Volume::default(),
            muted: false,
            follows: None,
            default_profile: None,
            playback: Playback::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip() {
        for text in ["local", "sonos:RINCON_1", "connect:a-b_c"] {
            assert_eq!(text.parse::<OutputId>().unwrap().to_string(), text);
        }
    }

    #[test]
    fn bad_ids_are_refused() {
        let long = format!("sonos:{}", "a".repeat(MAX_LENGTH + 1));
        for text in [
            "",
            "sonos",
            "sonos:",
            "connect:",
            "local:1",
            "airplay:1",
            "sonos:a\"/><x>&",
            "sonos:a#0",
            &long,
        ] {
            assert!(text.parse::<OutputId>().is_err(), "{text}");
        }
    }
}
