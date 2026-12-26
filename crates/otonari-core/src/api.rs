//! What the server and its web app tell each other, besides [`Command`](crate::Command) and
//! [`Event`](crate::Event).

use serde::{Deserialize, Serialize};

use crate::{Edit, MediaUri, OutputId, PlaylistChange, ProfileId, Query, Volume};

/// To read before an AI agent is let in.
pub const AGENT_RISK: &str = "Spotify's rules say not to create “an agent or assistant”, and not \
    to feed its content into AI models. Turning this on may break them, and Spotify could block \
    your client ID.";

#[derive(Clone, Serialize, Deserialize)]
pub struct Login {
    pub password: String,
}

/// Never shows the password.
impl std::fmt::Debug for Login {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Login").finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    /// The server's version. A web app with another one loads itself again.
    pub version: String,
}

/// Why something did not work, as a sentence to show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    pub error: String,
}

/// Asks about Spotify with the account of `profile`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ask {
    pub profile: ProfileId,
    pub query: Query,
}

/// Adds `media` to the library of `profile`, or removes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Save {
    pub profile: ProfileId,
    pub media: Vec<MediaUri>,
    pub saved: bool,
}

/// Keeps what `profile` searched for, or forgets it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeepSearch {
    pub profile: ProfileId,
    pub text: String,
    pub kept: bool,
}

/// Changes the tracks of a playlist with the account of `profile`. The answer is a
/// [`PlaylistVersion`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangePlaylist {
    pub profile: ProfileId,
    pub change: PlaylistChange,
}

/// Makes, renames or fills a playlist of `profile`. The answer is an [`Edited`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditPlaylists {
    pub profile: ProfileId,
    pub edit: Edit,
}

/// The playlist that was made or changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edited {
    pub playlist: MediaUri,
}

/// What the next [`PlaylistChange`] has to name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaylistVersion {
    pub version: String,
}

/// What the settings show besides people and rooms.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Setup {
    pub client_id: Option<String>,
    /// The address to enter for the Spotify app.
    pub redirect: String,
    /// Whether Spotify accepts that address. It wants HTTPS, or this very computer.
    pub can_log_in: bool,
    /// Whose Sonos account is whose, by serial.
    pub linked: Vec<(u32, ProfileId)>,
    /// Where an AI agent connects.
    pub agent_address: String,
    /// Whether one may.
    pub has_agent: bool,
}

/// What an AI agent has to send to get in. Nobody can look it up again.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentKey {
    pub key: String,
}

impl std::fmt::Debug for AgentKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentKey").finish_non_exhaustive()
    }
}

/// A Spotify account linked in Sonos.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SonosAccount {
    pub serial: u32,
    /// Titles saved from this account, to recognize it by.
    pub favorites: Vec<String>,
    /// Who it seems to belong to, because their library has the same titles.
    pub suggestion: Option<ProfileId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "change", rename_all = "snake_case", deny_unknown_fields)]
pub enum Change {
    ClientId {
        client_id: String,
    },
    AddPerson {
        name: String,
    },
    RemovePerson {
        profile: ProfileId,
    },
    LogOut {
        profile: ProfileId,
    },
    VolumeCap {
        profile: ProfileId,
        cap: Option<Volume>,
    },
    RoomOwner {
        room: OutputId,
        owner: Option<ProfileId>,
    },
    LinkSonos {
        profile: ProfileId,
        serial: u32,
    },
    /// Takes the key back from the AI agent.
    StopAgent,
}

/// Lets `profile` log in to Spotify. The answer is a [`LoginPage`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BeginLogin {
    pub profile: ProfileId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginPage {
    pub url: String,
}

/// `error` with a capital letter at the start.
pub fn sentence(error: impl std::fmt::Display) -> String {
    let error = error.to_string();
    let mut letters = error.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + letters.as_str()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_read_as_sentences() {
        assert_eq!(sentence("there is no output"), "There is no output");
        assert_eq!(sentence(""), "");
    }

    #[test]
    fn a_password_is_never_printed() {
        let login = Login {
            password: "secret".into(),
        };
        assert!(!format!("{login:?}").contains("secret"));
        let key = AgentKey {
            key: "secret".into(),
        };
        assert!(!format!("{key:?}").contains("secret"));
    }

    #[test]
    fn a_misspelled_change_is_refused() {
        let cap = r#"{"change":"volume_cap","profile":"kids","cap":25}"#;
        assert!(serde_json::from_str::<Change>(cap).is_ok());
        let cup = r#"{"change":"volume_cap","profile":"kids","cap":25,"cup":2}"#;
        assert!(serde_json::from_str::<Change>(cup).is_err());
    }
}
