//! The window's connection to the engine. Errors arrive as text, ready to be shown.

use std::path::Path;

use futures::{SinkExt as _, Stream};
use otonari_core::api::{SonosAccount, sentence as text};
use otonari_core::{
    Action, Answer, Command, Edit, Event, MediaUri, OutputId, PlaylistChange, ProfileId, Query,
    Queue, Volume,
};
use otonari_engine::{Engine, EngineError, Settings};
use tokio::sync::broadcast::error::RecvError;

use crate::desktop::agent::Door;

type Result<T> = std::result::Result<T, String>;

#[derive(Debug, Clone)]
pub struct Link {
    /// Previews have none.
    engine: Option<Engine>,
    can_change: bool,
}

impl Link {
    pub const fn new(engine: Engine) -> Self {
        Self {
            engine: Some(engine),
            can_change: true,
        }
    }

    /// Shows everything, and refuses every change.
    pub const fn only_looking(engine: Engine) -> Self {
        Self {
            engine: Some(engine),
            can_change: false,
        }
    }

    #[cfg(test)]
    pub const fn nowhere() -> Self {
        Self {
            engine: None,
            can_change: true,
        }
    }

    fn engine(&self) -> Result<&Engine> {
        let engine = self.engine.as_ref();
        engine.ok_or_else(|| "Otonari is not running".into())
    }

    pub const fn can_change(&self) -> bool {
        self.can_change
    }

    /// The engine, for whatever changes something.
    fn changing(&self) -> Result<&Engine> {
        if self.can_change {
            self.engine()
        } else {
            Err("Otonari was started to look only".into())
        }
    }

    /// Changes something in the settings.
    pub fn set<T>(
        &self,
        change: impl FnOnce(&Engine) -> std::result::Result<T, EngineError>,
    ) -> Result<T> {
        change(self.changing()?).map_err(text)
    }

    /// Lets AI agents on this computer in, until the door is dropped.
    pub fn let_agents_in(&self, folder: &Path) -> Result<Door> {
        let door = Door::open(self.changing()?.clone(), folder);
        door.map_err(|error| format!("AI agents cannot connect: {error}"))
    }

    pub fn settings(&self) -> Settings {
        let engine = self.engine.as_ref();
        engine.map(Engine::settings).unwrap_or_default()
    }

    /// Everything as it is now, and then every change.
    pub fn events(self) -> impl Stream<Item = Event> {
        iced::stream::channel(64, async move |mut output| {
            let Some(engine) = self.engine else { return };
            loop {
                let (now, mut events) = engine.subscribe();
                if output.send(now).await.is_err() {
                    return;
                }
                loop {
                    match events.recv().await {
                        Ok(event) => {
                            if output.send(event).await.is_err() {
                                return;
                            }
                        }
                        Err(RecvError::Lagged(_)) => break,
                        Err(RecvError::Closed) => return,
                    }
                }
            }
        })
    }

    pub async fn execute(self, output: OutputId, action: Action) -> Result<()> {
        let command = Command::new(output, action).map_err(text)?;
        self.changing()?.execute(&command).await.map_err(text)
    }

    pub async fn ask(self, profile: ProfileId, query: Query) -> Result<Answer> {
        self.engine()?.ask(&profile, &query).await.map_err(text)
    }

    pub async fn save(self, profile: ProfileId, media: MediaUri, saved: bool) -> Result<()> {
        let engine = self.changing()?;
        engine.save(&profile, &[media], saved).await.map_err(text)
    }

    /// Returns the new version of the playlist.
    pub async fn change_playlist(
        self,
        profile: ProfileId,
        change: PlaylistChange,
    ) -> Result<String> {
        let engine = self.changing()?;
        let version = engine.change_playlist(&profile, &change).await;
        version.map_err(text)
    }

    /// Returns the playlist that was made or changed.
    pub async fn edit(self, profile: ProfileId, edit: Edit) -> Result<MediaUri> {
        let engine = self.changing()?;
        engine.edit(&profile, &edit).await.map_err(text)
    }

    pub async fn queue(self, output: OutputId) -> Result<Queue> {
        self.engine()?.queue(&output).await.map_err(text)
    }

    pub async fn art(self, url: String) -> Result<Vec<u8>> {
        self.engine()?.art(&url).await.map_err(text)
    }

    pub async fn limit(self, profile: ProfileId, cap: Option<Volume>) -> Result<()> {
        let engine = self.changing()?;
        engine.set_volume_cap(&profile, cap).await.map_err(text)
    }

    pub async fn own(self, room: OutputId, owner: Option<ProfileId>) -> Result<()> {
        let engine = self.changing()?;
        let done = engine.set_room_owner(&room, owner.as_ref()).await;
        done.map_err(text)
    }

    pub async fn play_here(self, enabled: bool) -> Result<()> {
        self.changing()?.play_here(enabled).await.map_err(text)
    }

    pub async fn sonos_accounts(self) -> Result<Vec<SonosAccount>> {
        self.changing()?.sonos_accounts().await.map_err(text)
    }

    pub async fn link_sonos(self, profile: ProfileId, serial: u32) -> Result<()> {
        let engine = self.changing()?;
        engine.link_sonos(&profile, serial).await.map_err(text)
    }

    pub async fn finish_login(self, query: String) -> Result<ProfileId> {
        self.changing()?.finish_login(&query).await.map_err(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn nothing_changes_while_only_looking() {
        let folder = tempfile::tempdir().unwrap();
        let store = otonari_engine::Store::open(folder.path()).unwrap();
        // With an address, nobody searches the network for speakers.
        let settings = r#"{"sonos": {"speakers": ["127.0.0.1:9"]}}"#;
        std::fs::write(folder.path().join("settings.json"), settings).unwrap();
        let engine = Engine::start(otonari_engine::Config::new(store)).unwrap();
        let link = Link::only_looking(engine);
        let refused = "Otonari was started to look only";
        let room: OutputId = "sonos:RINCON_1".parse().unwrap();
        let sam: ProfileId = "sam".parse().unwrap();
        let song: MediaUri = "spotify:track:0000000000000000000001".parse().unwrap();
        let played = link.clone().execute(room, Action::Resume).await;
        assert_eq!(played.unwrap_err(), refused);
        let saved = link.clone().save(sam.clone(), song, true).await;
        assert_eq!(saved.unwrap_err(), refused);
        let playlist: MediaUri = "spotify:playlist:0000000000000000000001".parse().unwrap();
        let change = PlaylistChange {
            playlist: playlist.clone(),
            step: otonari_core::Step::Move {
                position: 1,
                before: 0,
            },
            version: "v1".into(),
        };
        let changed = link.clone().change_playlist(sam.clone(), change).await;
        assert_eq!(changed.unwrap_err(), refused);
        let name = "Rain".parse().unwrap();
        let rename = Edit::Rename { playlist, name };
        let renamed = link.clone().edit(sam.clone(), rename).await;
        assert_eq!(renamed.unwrap_err(), refused);
        assert_eq!(link.clone().sonos_accounts().await.unwrap_err(), refused);
        let linked = link.clone().link_sonos(sam, 1).await;
        assert_eq!(linked.unwrap_err(), refused);
        let played = link.clone().play_here(true).await;
        assert_eq!(played.unwrap_err(), refused);
        let added = link.set(|engine| engine.add_person("Sam"));
        assert_eq!(added.unwrap_err(), refused);
        assert!(link.let_agents_in(folder.path()).is_err());
        assert!(link.settings().people.is_empty());
    }

    #[test]
    fn a_preview_has_no_engine() {
        assert!(Link::nowhere().engine().is_err());
    }
}
