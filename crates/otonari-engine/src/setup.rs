//! Setting up: people, their logins, and which Sonos account is whose.

use std::collections::BTreeSet;

use otonari_core::{MediaUri, OutputId, ProfileId, Status, Volume};
use otonari_sonos::{Account, Speaker};
use otonari_spotify::ClientId;
use url::Url;

use crate::EngineError;
use crate::engine::{Engine, Shared};
use crate::settings::Person;

/// A Spotify account linked in Sonos. Its token stays in the engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SonosAccount {
    pub serial: u32,
    /// Titles saved from this account, to recognize it by.
    pub favorites: Vec<String>,
    /// Who it seems to belong to, because their library has the same titles.
    pub suggestion: Option<ProfileId>,
}

impl Engine {
    /// Everybody has to log in again after a change: a login belongs to one app.
    pub fn set_client_id(&self, client: ClientId) -> Result<(), EngineError> {
        if self.shared.settings().client_id.as_ref() == Some(&client) {
            return Ok(());
        }
        self.shared.change_settings(|settings| {
            settings.client_id = Some(client);
            for person in &mut settings.people {
                person.spotify_id = None;
                self.shared.log_out(&person.id)?;
            }
            Ok(())
        })
    }

    pub fn add_person(&self, name: &str) -> Result<ProfileId, EngineError> {
        self.shared.change_settings(|settings| {
            let id = settings.new_id(name);
            settings.people.push(Person {
                id: id.clone(),
                name: name.trim().to_owned(),
                sonos: None,
                spotify_id: None,
                volume_cap: None,
            });
            Ok(id)
        })
    }

    pub fn remove_person(&self, id: &ProfileId) -> Result<(), EngineError> {
        self.shared.change_settings(|settings| {
            if settings.person(id).is_none() {
                return Err(EngineError::UnknownProfile(id.clone()));
            }
            self.shared.log_out(id)?;
            settings.people.retain(|person| person.id != *id);
            settings.rooms.retain(|_, owner| owner != id);
            Ok(())
        })
    }

    pub fn rename_person(&self, id: &ProfileId, name: &str) -> Result<(), EngineError> {
        let name = name.trim().to_owned();
        self.shared.change_person(id, |person| person.name = name)
    }

    /// What is louder now is turned down at once.
    pub async fn set_volume_cap(
        &self,
        id: &ProfileId,
        cap: Option<Volume>,
    ) -> Result<(), EngineError> {
        self.shared
            .change_person(id, |person| person.volume_cap = cap)?;
        self.shared.apply_limits().await
    }

    /// Whose account plays in `room` unless told otherwise. Their limit holds there at once.
    pub async fn set_room_owner(
        &self,
        room: &OutputId,
        owner: Option<&ProfileId>,
    ) -> Result<(), EngineError> {
        if let Some(owner) = owner {
            self.shared.person(owner)?;
        }
        self.shared.change_settings(|settings| {
            match owner {
                Some(owner) => settings.rooms.insert(room.clone(), owner.clone()),
                None => settings.rooms.remove(room),
            };
            Ok(())
        })?;
        self.shared.apply_limits().await
    }

    /// The page where `id` allows Otonari to use their account. Spotify then sends the browser to
    /// `redirect`, and [`finish_login`](Self::finish_login) takes it from there.
    pub fn begin_login(&self, id: &ProfileId, redirect: &str) -> Result<Url, EngineError> {
        self.shared.begin_login(id, redirect)
    }

    /// Takes the query of the page Spotify sent the browser back to.
    pub async fn finish_login(&self, query: &str) -> Result<ProfileId, EngineError> {
        self.shared.finish_login(query).await
    }

    pub fn log_out(&self, id: &ProfileId) -> Result<(), EngineError> {
        self.shared.change_settings(|settings| {
            let person = settings.person_mut(id)?;
            person.spotify_id = None;
            self.shared.log_out(id)
        })
    }

    /// The Spotify accounts linked in Sonos. Makes no sound, but briefly adds a track to the end of
    /// a queue, because that is the only way to learn an account's serial.
    pub async fn sonos_accounts(&self) -> Result<Vec<SonosAccount>, EngineError> {
        let libraries = self.libraries().await;
        let found = self.shared.find_accounts(&libraries).await?;
        let accounts = found.into_iter().map(|(account, favorites)| SonosAccount {
            serial: account.serial,
            suggestion: owner(&favorites, &libraries),
            favorites,
        });
        Ok(accounts.collect())
    }

    /// Lets `id` play in Sonos rooms from the account with this serial.
    pub async fn link_sonos(&self, id: &ProfileId, serial: u32) -> Result<(), EngineError> {
        self.shared.person(id)?;
        let libraries = self.libraries().await;
        let found = self.shared.find_accounts(&libraries).await?;
        let mut accounts = found.into_iter().map(|(account, _)| account);
        let account =
            accounts
                .find(|account| account.serial == serial)
                .ok_or(EngineError::Unsupported(
                    "this Spotify account is not linked in Sonos any more",
                ))?;
        self.shared.change_settings(|settings| {
            if let Some(other) = settings.by_serial(serial).filter(|other| *other != id) {
                let other = settings.person(other).map(|other| other.name.clone());
                return Err(EngineError::SameAccount(other.unwrap_or_default()));
            }
            settings.person_mut(id)?.sonos = Some(account);
            Ok(())
        })?;
        self.shared.apply_limits().await
    }

    async fn libraries(&self) -> Vec<Library> {
        let mut libraries = Vec::new();
        for (owner, spotify) in self.shared.accounts() {
            let answers = tokio::try_join!(
                spotify.playlists(0),
                spotify.saved_albums(0),
                spotify.recent_tracks()
            );
            match answers {
                Ok((playlists, albums, recent)) => {
                    let entries = playlists.items.into_iter().chain(albums.items);
                    libraries.push(Library {
                        owner,
                        titles: entries.map(|entry| entry.title).collect(),
                        track: recent.into_iter().find_map(|item| item.uri),
                    });
                }
                Err(error) => {
                    let error = self.shared.failed(&owner, &spotify, error);
                    tracing::warn!(error = &error as &dyn std::error::Error, %owner, "cannot compare a library with Sonos");
                }
            }
        }
        libraries
    }
}

struct Library {
    owner: ProfileId,
    titles: BTreeSet<String>,
    track: Option<MediaUri>,
}

/// Whose library has the most of `favorites`. Nobody's when two are level.
fn owner(favorites: &[String], libraries: &[Library]) -> Option<ProfileId> {
    let count = |library: &Library| {
        let titles = favorites.iter();
        titles
            .filter(|title| library.titles.contains(*title))
            .count()
    };
    let best = libraries.iter().map(count).max().filter(|best| *best > 0)?;
    let mut owners = libraries.iter().filter(|library| count(library) == best);
    let owner = owners.next()?;
    owners.next().is_none().then(|| owner.owner.clone())
}

impl Shared {
    fn change_person(
        &self,
        id: &ProfileId,
        change: impl FnOnce(&mut Person),
    ) -> Result<(), EngineError> {
        self.change_settings(|settings| {
            change(settings.person_mut(id)?);
            Ok(())
        })
    }

    async fn find_accounts(
        &self,
        libraries: &[Library],
    ) -> Result<Vec<(Account, Vec<String>)>, EngineError> {
        let speaker = self.quiet_speaker()?;
        let mut tracks = libraries.iter().filter_map(|library| library.track.clone());
        let track = tracks.next().ok_or(EngineError::Unsupported(
            "log in to Spotify and play something there first",
        ))?;
        let mut accounts = Vec::new();
        for linked in speaker.linked_accounts().await? {
            let token = linked.token;
            if let Some(serial) = speaker.serial_of(&token, &track).await? {
                accounts.push((Account { token, serial }, linked.favorites));
            }
        }
        Ok(accounts)
    }

    /// A room that leads its group, preferably one where nothing plays.
    fn quiet_speaker(&self) -> Result<Speaker, EngineError> {
        let state = self.state().clone();
        let leaders = state.outputs().values();
        let quietest = leaders
            .filter(|output| output.follows.is_none())
            .filter_map(|output| match &output.id {
                OutputId::Sonos(room) => Some((output.playback.status, room)),
                _ => None,
            })
            .min_by_key(|(status, _)| *status != Status::Stopped);
        let (_, room) = quietest.ok_or(EngineError::Unsupported("no Sonos speaker was found"))?;
        self.speaker(room)
    }
}
