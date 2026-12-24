//! Spotify URIs, checked at the boundary so that no other text reaches a speaker.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

const ID_LENGTH: usize = 22;
const LINK_PREFIX: &str = "https://open.spotify.com/";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaKind {
    Track,
    Album,
    Playlist,
    Artist,
    Show,
    Episode,
}

impl MediaKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Track => "track",
            Self::Album => "album",
            Self::Playlist => "playlist",
            Self::Artist => "artist",
            Self::Show => "show",
            Self::Episode => "episode",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        [
            Self::Track,
            Self::Album,
            Self::Playlist,
            Self::Artist,
            Self::Show,
            Self::Episode,
        ]
        .into_iter()
        .find(|kind| kind.as_str() == text)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("not a Spotify URI or link: {0:?}")]
pub struct InvalidMediaUri(String);

/// A `spotify:<kind>:<id>` URI. Also parses `https://open.spotify.com/…` links.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct MediaUri {
    kind: MediaKind,
    id: String,
}

impl MediaUri {
    pub const fn kind(&self) -> MediaKind {
        self.kind
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// The address to share.
    pub fn link(&self) -> String {
        format!("{LINK_PREFIX}{}/{}", self.kind.as_str(), self.id)
    }
}

impl FromStr for MediaUri {
    type Err = InvalidMediaUri;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let invalid = || InvalidMediaUri(text.chars().take(100).collect());
        let (kind, id) = if let Some(path) = text.strip_prefix(LINK_PREFIX) {
            let path = path.split(['?', '#']).next().unwrap_or_default();
            let mut parts = path.trim_end_matches('/').rsplitn(3, '/');
            let id = parts.next().ok_or_else(invalid)?;
            let kind = parts.next().ok_or_else(invalid)?;
            if parts
                .next()
                .is_some_and(|locale| !locale.starts_with("intl-") || locale.contains('/'))
            {
                return Err(invalid());
            }
            (kind, id)
        } else {
            text.strip_prefix("spotify:")
                .and_then(|rest| rest.split_once(':'))
                .ok_or_else(invalid)?
        };
        let kind = MediaKind::parse(kind).ok_or_else(invalid)?;
        if id.len() != ID_LENGTH || !id.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
            return Err(invalid());
        }
        Ok(Self {
            kind,
            id: id.to_owned(),
        })
    }
}

impl fmt::Display for MediaUri {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "spotify:{}:{}", self.kind.as_str(), self.id)
    }
}

impl TryFrom<String> for MediaUri {
    type Error = InvalidMediaUri;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<MediaUri> for String {
    fn from(uri: MediaUri) -> Self {
        uri.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "4uLU6hMCjMI75M1A2tKUQC";

    #[test]
    fn uris_round_trip() {
        for kind in ["track", "album", "playlist", "artist", "show", "episode"] {
            let text = format!("spotify:{kind}:{ID}");
            let uri: MediaUri = text.parse().unwrap();
            assert_eq!(uri.to_string(), text);
            assert_eq!(uri.id(), ID);
            assert_eq!(uri.kind().as_str(), kind);
            assert_eq!(uri.link().parse(), Ok(uri));
        }
    }

    #[test]
    fn links_become_uris() {
        for link in [
            format!("https://open.spotify.com/track/{ID}"),
            format!("https://open.spotify.com/track/{ID}?si=abc"),
            format!("https://open.spotify.com/intl-de/track/{ID}/"),
        ] {
            let uri: MediaUri = link.parse().unwrap();
            assert_eq!(uri.to_string(), format!("spotify:track:{ID}"));
        }
    }

    #[test]
    fn anything_else_is_refused() {
        for text in [
            "",
            "spotify:track:",
            "spotify:track:short",
            "spotify:user:4uLU6hMCjMI75M1A2tKUQC",
            "spotify:track:4uLU6hMCjMI75M1A2tKU<>",
            "https://example.com/track/4uLU6hMCjMI75M1A2tKUQC",
            "https://open.spotify.com/evil/track/4uLU6hMCjMI75M1A2tKUQC",
            "https://open.spotify.com/intl-de/evil/track/4uLU6hMCjMI75M1A2tKUQC",
            "https://open.spotify.com/4uLU6hMCjMI75M1A2tKUQC",
            "x-rincon-queue:RINCON_1#0",
        ] {
            assert!(text.parse::<MediaUri>().is_err(), "{text}");
        }
    }

    #[test]
    fn json_is_validated() {
        let uri: MediaUri = serde_json::from_str(&format!("\"spotify:album:{ID}\"")).unwrap();
        assert_eq!(uri.kind(), MediaKind::Album);
        assert!(serde_json::from_str::<MediaUri>("\"nonsense\"").is_err());
    }
}
