//! What the household has set up.

use std::collections::BTreeMap;
use std::net::SocketAddr;

use otonari_core::{OutputId, Profile, ProfileId, Volume};
use otonari_sonos::Account;
use otonari_spotify::ClientId;
use serde::{Deserialize, Serialize};

use crate::EngineError;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub client_id: Option<ClientId>,
    pub people: Vec<Person>,
    /// Whose account plays in a room unless told otherwise.
    pub rooms: BTreeMap<OutputId, ProfileId>,
    pub sonos: SonosSettings,
    pub local: LocalSettings,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    pub id: ProfileId,
    pub name: String,
    #[serde(default)]
    pub sonos: Option<Account>,
    /// The ID of the Spotify account, to notice when two people log in with the same one.
    #[serde(default)]
    pub spotify_id: Option<String>,
    #[serde(default)]
    pub volume_cap: Option<Volume>,
}

/// For networks where speakers cannot be found or cannot call back, such as Docker's.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SonosSettings {
    pub speakers: Vec<SocketAddr>,
    pub event_port: u16,
    pub event_address: Option<SocketAddr>,
}

/// Playing on this computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalSettings {
    pub enabled: bool,
    pub volume: Volume,
}

impl Default for LocalSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            volume: Volume::new(25),
        }
    }
}

impl Settings {
    pub fn person(&self, id: &ProfileId) -> Option<&Person> {
        self.people.iter().find(|person| person.id == *id)
    }

    pub fn person_mut(&mut self, id: &ProfileId) -> Result<&mut Person, EngineError> {
        let mut people = self.people.iter_mut();
        people
            .find(|person| person.id == *id)
            .ok_or_else(|| EngineError::UnknownProfile(id.clone()))
    }

    /// Whose Sonos account has this `sn`.
    pub fn by_serial(&self, serial: u32) -> Option<&ProfileId> {
        let has_serial = |person: &&Person| {
            let account = person.sonos.as_ref();
            account.is_some_and(|account| account.serial == serial)
        };
        self.people.iter().find(has_serial).map(|person| &person.id)
    }

    /// An ID that is not taken yet and looks like `name`.
    pub fn new_id(&self, name: &str) -> ProfileId {
        let slug: String = name
            .to_lowercase()
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .take(20)
            .collect();
        let slug = if slug.is_empty() { "person" } else { &slug };
        (1..=self.people.len() + 1)
            .map(|number| match number {
                1 => slug.to_owned(),
                _ => format!("{slug}-{number}"),
            })
            .filter_map(|id| id.parse().ok())
            .find(|id| self.person(id).is_none())
            .expect("there are more numbers than people")
    }
}

impl Person {
    pub(crate) fn profile(&self, login_until: Option<u64>) -> Profile {
        Profile {
            id: self.id.clone(),
            name: self.name.clone(),
            has_sonos: self.sonos.is_some(),
            has_spotify: login_until.is_some(),
            login_until,
            volume_cap: self.volume_cap,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everybody_gets_an_id() {
        let mut settings = Settings::default();
        for (name, expected) in [
            ("Sam", "sam"),
            ("sam!", "sam-2"),
            ("Zoë & Kids", "zokids"),
            ("子供", "person"),
        ] {
            let id = settings.new_id(name);
            assert_eq!(id.as_str(), expected);
            settings.people.push(Person {
                id,
                name: name.into(),
                sonos: None,
                spotify_id: None,
                volume_cap: None,
            });
        }
    }
}
