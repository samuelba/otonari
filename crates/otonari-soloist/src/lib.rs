//! Plays on this computer with [Spotify Soloist](https://developer.spotify.com/documentation/soloist).
//! It is a program of its own that the user installs, started here and controlled over a WebSocket
//! that only this computer can reach.

mod connection;
mod level;
mod log;
mod player;
mod process;
mod service;
mod wire;

use std::time::{SystemTime, UNIX_EPOCH};

use otonari_core::{DeviceId, LocalPlayer, Playback, Queue, Volume};

pub use service::{Config, Soloist};

/// Where everybody gets the program and a key for it.
pub const DOWNLOAD: &str =
    "https://developer.spotify.com/documentation/soloist/tutorials/getting-started";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SoloistError {
    #[error("this computer is not ready to play")]
    NotReady,
    #[error("Soloist does not answer")]
    NoAnswer,
    #[error("Soloist refused: {0}")]
    Refused(String),
}

/// What this computer plays, and whether it can.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    pub local: LocalPlayer,
    /// What Spotify calls this computer.
    pub device: Option<DeviceId>,
    /// The ID of the Spotify account it plays from. Not known when Soloist ran before.
    pub account: Option<String>,
    /// Whether its account plays here and not on another device.
    pub is_active: bool,
    pub volume: Volume,
    pub muted: bool,
    pub playback: Playback,
    /// The current track and a few of the next ones.
    pub queue: Queue,
}

fn now_ms() -> u64 {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
}
