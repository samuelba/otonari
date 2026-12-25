//! Spotify Connect: other devices that play from this account.

use std::time::{SystemTime, UNIX_EPOCH};

use otonari_core::{
    DeviceId, MediaKind, MediaUri, Output, OutputId, Playback, Repeat, Status, Volume,
};
use reqwest::{Method, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::client::Call;
use crate::wire::Track;
use crate::{Spotify, SpotifyError};

pub(crate) const PLAYBACK: &str = "/me/player";
pub(crate) const DEVICES: &str = "/me/player/devices";

/// What to start.
#[derive(Debug, Clone, Copy)]
pub enum Start<'a> {
    /// An album, artist or playlist.
    Collection(&'a MediaUri),
    Tracks(&'a [MediaUri]),
}

#[derive(Deserialize)]
struct Device {
    /// Missing for devices that apps may not control.
    id: Option<String>,
    name: String,
    #[serde(default)]
    is_restricted: bool,
    volume_percent: Option<u8>,
}

impl Device {
    fn output(self) -> Option<Output> {
        if self.is_restricted {
            return None;
        }
        let id: DeviceId = self.id?.parse().ok()?;
        let mut output = Output::new(OutputId::Connect(id), self.name);
        output.volume = Volume::new(self.volume_percent.unwrap_or(100));
        Some(output)
    }
}

#[derive(Deserialize)]
struct Devices {
    devices: Vec<Device>,
}

#[derive(Deserialize)]
struct Current {
    device: Device,
    #[serde(default)]
    shuffle_state: bool,
    #[serde(default)]
    repeat_state: String,
    progress_ms: Option<u64>,
    #[serde(default)]
    is_playing: bool,
    /// An advert has none.
    item: Option<Value>,
}

impl Spotify {
    pub async fn devices(&self) -> Result<Vec<Output>, SpotifyError> {
        let Devices { devices } = self.fetch(Call::get(DEVICES)).await?;
        Ok(devices.into_iter().filter_map(Device::output).collect())
    }

    /// The device that plays and what it plays. `None` when there is none.
    pub async fn playing(&self) -> Result<Option<Output>, SpotifyError> {
        let call = Call::get(PLAYBACK).query("additional_types", "track,episode");
        let response = self.send(call).await?;
        if response.status() == StatusCode::NO_CONTENT {
            return Ok(None);
        }
        let current: Current = response.json().await?;
        let item = current
            .item
            .and_then(|item| serde_json::from_value::<Track>(item).ok())
            .map(Track::item);
        let playback = Playback {
            status: match (current.is_playing, &item) {
                (true, _) => Status::Playing,
                (false, Some(_)) => Status::Paused,
                (false, None) => Status::Stopped,
            },
            item,
            profile: None,
            position_ms: current.progress_ms.unwrap_or_default(),
            measured_at_ms: now_ms(),
            shuffle: current.shuffle_state,
            repeat: match current.repeat_state.as_str() {
                "track" => Repeat::One,
                "context" => Repeat::All,
                _ => Repeat::Off,
            },
            crossfade: None,
            trouble: None,
        };
        Ok(current
            .device
            .output()
            .map(|output| Output { playback, ..output }))
    }

    pub async fn start(&self, device: &DeviceId, start: Start<'_>) -> Result<(), SpotifyError> {
        let body = match start {
            Start::Collection(uri) => match uri.kind() {
                kind @ (MediaKind::Track | MediaKind::Episode) => {
                    return Err(SpotifyError::Unsupported(kind));
                }
                _ => json!({"context_uri": uri}),
            },
            Start::Tracks(tracks) => {
                check_tracks(tracks)?;
                json!({"uris": tracks})
            }
        };
        self.control(Method::PUT, "/play", device, |call| call.body(body))
            .await
    }

    /// Adds to the end of what was queued by hand, which plays before the rest of an album.
    pub async fn enqueue(&self, device: &DeviceId, track: &MediaUri) -> Result<(), SpotifyError> {
        check_tracks(std::slice::from_ref(track))?;
        self.control(Method::POST, "/queue", device, |call| {
            call.query("uri", track)
        })
        .await
    }

    /// Moves what is playing to `device`.
    pub async fn transfer(&self, device: &DeviceId, play: bool) -> Result<(), SpotifyError> {
        let call = Call::new(Method::PUT, "/me/player")
            .body(json!({"device_ids": [device.as_str()], "play": play}));
        self.send(call).await.map(drop)
    }

    pub async fn resume(&self, device: &DeviceId) -> Result<(), SpotifyError> {
        self.control(Method::PUT, "/play", device, |call| call)
            .await
    }

    pub async fn pause(&self, device: &DeviceId) -> Result<(), SpotifyError> {
        self.control(Method::PUT, "/pause", device, |call| call)
            .await
    }

    pub async fn next(&self, device: &DeviceId) -> Result<(), SpotifyError> {
        self.control(Method::POST, "/next", device, |call| call)
            .await
    }

    pub async fn previous(&self, device: &DeviceId) -> Result<(), SpotifyError> {
        self.control(Method::POST, "/previous", device, |call| call)
            .await
    }

    pub async fn seek(&self, device: &DeviceId, position_ms: u64) -> Result<(), SpotifyError> {
        self.control(Method::PUT, "/seek", device, |call| {
            call.query("position_ms", position_ms)
        })
        .await
    }

    pub async fn set_volume(&self, device: &DeviceId, volume: Volume) -> Result<(), SpotifyError> {
        self.control(Method::PUT, "/volume", device, |call| {
            call.query("volume_percent", volume.percent())
        })
        .await
    }

    pub async fn set_shuffle(&self, device: &DeviceId, shuffle: bool) -> Result<(), SpotifyError> {
        self.control(Method::PUT, "/shuffle", device, |call| {
            call.query("state", shuffle)
        })
        .await
    }

    pub async fn set_repeat(&self, device: &DeviceId, repeat: Repeat) -> Result<(), SpotifyError> {
        let state = match repeat {
            Repeat::Off => "off",
            Repeat::All => "context",
            Repeat::One => "track",
        };
        self.control(Method::PUT, "/repeat", device, |call| {
            call.query("state", state)
        })
        .await
    }

    /// Always names the device: without one, Spotify acts on whichever was used last, which may be
    /// in another room.
    async fn control(
        &self,
        method: Method,
        path: &str,
        device: &DeviceId,
        fill: impl FnOnce(Call) -> Call,
    ) -> Result<(), SpotifyError> {
        let call =
            Call::new(method, format!("/me/player{path}")).query("device_id", device.as_str());
        self.send(fill(call)).await.map(drop)
    }
}

fn check_tracks(tracks: &[MediaUri]) -> Result<(), SpotifyError> {
    match tracks
        .iter()
        .map(MediaUri::kind)
        .find(|kind| !matches!(kind, MediaKind::Track | MediaKind::Episode))
    {
        Some(kind) => Err(SpotifyError::Unsupported(kind)),
        None => Ok(()),
    }
}

fn now_ms() -> u64 {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
}
