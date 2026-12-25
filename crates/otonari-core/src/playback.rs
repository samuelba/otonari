//! What an output is playing.

use serde::{Deserialize, Serialize};

use crate::{MediaUri, ProfileId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    #[default]
    Stopped,
    Loading,
    Playing,
    /// Told to play, but nothing is heard, such as from a browser tab that sleeps.
    Stalled,
    Paused,
}

impl Status {
    /// Whether the big button pauses.
    pub const fn is_on(self) -> bool {
        matches!(self, Self::Playing | Self::Loading | Self::Stalled)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    /// `None` for what Spotify does not know, such as a radio station.
    pub uri: Option<MediaUri>,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub art_url: Option<String>,
    pub duration_ms: Option<u64>,
}

/// Why a song did not play, or stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cause {
    /// Spotify plays from an account in one place at a time.
    PlaysElsewhere,
    /// Spotify does not let the account play this song.
    NotAllowed,
    #[serde(other)]
    Unknown,
}

/// A song that did not play, although nobody stopped it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trouble {
    /// Empty when it is not known.
    pub title: String,
    pub cause: Cause,
    /// When it was told, on the engine's clock.
    pub since_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Playback {
    pub status: Status,
    pub item: Option<Item>,
    /// Whose account plays. `None` when it was started outside Otonari.
    pub profile: Option<ProfileId>,
    /// The position at `measured_at_ms`.
    pub position_ms: u64,
    /// Unix time in milliseconds, on the engine's clock.
    pub measured_at_ms: u64,
    pub shuffle: bool,
    pub repeat: Repeat,
    /// Whether songs fade into each other. `None` where that cannot be chosen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crossfade: Option<bool>,
    /// The last song that did not play, until other music has played for a while.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trouble: Option<Trouble>,
}

impl Playback {
    /// The position at `now_ms`, so that a progress bar moves without asking the speaker. `now_ms`
    /// is on the engine's clock: a client on another machine corrects its own with the time in
    /// [`Event::Snapshot`](crate::Event::Snapshot).
    pub fn position_at(&self, now_ms: u64) -> u64 {
        let elapsed = if self.status == Status::Playing {
            now_ms.saturating_sub(self.measured_at_ms)
        } else {
            0
        };
        let position = self.position_ms.saturating_add(elapsed);
        match self.item.as_ref().and_then(|item| item.duration_ms) {
            Some(duration) => position.min(duration),
            None => position,
        }
    }

    /// How much of the track is over at `position_ms`, from 0 to 1. `None` when nobody knows how
    /// long it is, such as for a radio station.
    #[allow(clippy::cast_precision_loss)] // a track has at most a few hours
    pub fn share_of(&self, position_ms: u64) -> Option<f64> {
        let duration = self.item.as_ref()?.duration_ms.filter(|all| *all > 0)?;
        Some((position_ms as f64 / duration as f64).min(1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playback(status: Status) -> Playback {
        Playback {
            status,
            item: Some(Item {
                uri: None,
                title: "Song".into(),
                artist: "Artist".into(),
                album: "Album".into(),
                art_url: None,
                duration_ms: Some(10_000),
            }),
            position_ms: 1_000,
            measured_at_ms: 50_000,
            ..Playback::default()
        }
    }

    #[test]
    fn only_playing_moves_on() {
        assert_eq!(playback(Status::Playing).position_at(52_000), 3_000);
        assert_eq!(playback(Status::Paused).position_at(52_000), 1_000);
        assert_eq!(playback(Status::Stalled).position_at(52_000), 1_000);
    }

    #[test]
    fn stays_within_the_track() {
        assert_eq!(playback(Status::Playing).position_at(900_000), 10_000);
        assert_eq!(playback(Status::Playing).position_at(0), 1_000);
    }

    #[test]
    fn a_share_needs_a_duration() {
        let mut playback = playback(Status::Playing);
        assert_eq!(playback.share_of(0), Some(0.0));
        assert_eq!(playback.share_of(2_500), Some(0.25));
        assert_eq!(playback.share_of(10_000), Some(1.0));
        assert_eq!(playback.share_of(90_000), Some(1.0));
        for unknown in [Some(0), None] {
            playback.item.as_mut().unwrap().duration_ms = unknown;
            assert_eq!(playback.share_of(2_500), None);
        }
        assert_eq!(Playback::default().share_of(2_500), None);
    }
}
