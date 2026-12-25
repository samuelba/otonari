//! What the desktop app, the web app and an agent can ask for. Unknown fields are errors: ignoring a
//! misspelled `profile` would play from the wrong account.

use std::num::{NonZeroU16, NonZeroU32};

use serde::{Deserialize, Serialize};

use crate::{MediaUri, OutputId, ProfileId, Repeat, Volume};

/// The most that can be queued at once.
const MAX_MEDIA: usize = 500;
/// Sonos counts no further than a minute less than a day.
const LONGEST_SLEEP: u16 = 24 * 60 - 1;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InvalidCommand {
    #[error("choose between 1 and {MAX_MEDIA} items, not {0}")]
    MediaCount(usize),
    #[error("a room cannot join itself")]
    JoinsItself,
    #[error("a sleep timer runs for at most {LONGEST_SLEEP} minutes, not {0}")]
    SleepsTooLong(NonZeroU16),
}

/// Between 1 and 500 things to play or to put into a playlist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Vec<MediaUri>", into = "Vec<MediaUri>")]
pub struct MediaList(Vec<MediaUri>);

impl MediaList {
    pub fn one(media: MediaUri) -> Self {
        Self(vec![media])
    }

    pub fn as_slice(&self) -> &[MediaUri] {
        &self.0
    }
}

impl TryFrom<Vec<MediaUri>> for MediaList {
    type Error = InvalidCommand;

    fn try_from(media: Vec<MediaUri>) -> Result<Self, Self::Error> {
        if (1..=MAX_MEDIA).contains(&media.len()) {
            Ok(Self(media))
        } else {
            Err(InvalidCommand::MediaCount(media.len()))
        }
    }
}

impl From<MediaList> for Vec<MediaUri> {
    fn from(media: MediaList) -> Self {
        media.0
    }
}

/// `{"output": "sonos:…", "action": {"type": "pause"}}`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Wire")]
pub struct Command {
    output: OutputId,
    action: Action,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    output: OutputId,
    action: Action,
}

impl TryFrom<Wire> for Command {
    type Error = InvalidCommand;

    fn try_from(Wire { output, action }: Wire) -> Result<Self, Self::Error> {
        Self::new(output, action)
    }
}

impl Command {
    pub fn new(output: OutputId, action: Action) -> Result<Self, InvalidCommand> {
        match &action {
            Action::Join { leader } if *leader == output => Err(InvalidCommand::JoinsItself),
            Action::StartSleepTimer { minutes } if minutes.get() > LONGEST_SLEEP => {
                Err(InvalidCommand::SleepsTooLong(*minutes))
            }
            _ => Ok(Self { output, action }),
        }
    }

    pub const fn output(&self) -> &OutputId {
        &self.output
    }

    pub const fn action(&self) -> &Action {
        &self.action
    }
}

/// An album or a playlist that `media` is the end of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Within {
    pub of: MediaUri,
    /// How many of its tracks come before.
    pub position: u32,
    /// How many tracks it has altogether.
    pub length: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayMode {
    /// Replaces the queue and starts.
    #[default]
    Now,
    Next,
    Last,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Play {
        media: MediaList,
        /// The output's default profile when absent.
        #[serde(default)]
        profile: Option<ProfileId>,
        #[serde(default)]
        mode: PlayMode,
        /// Where `media` comes from. Sonos gets the whole list then if that is faster.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        within: Option<Within>,
    },
    Resume,
    Pause,
    Next,
    Previous,
    Seek {
        position_ms: u64,
    },
    SetVolume {
        volume: Volume,
    },
    SetMuted {
        muted: bool,
    },
    SetShuffle {
        shuffle: bool,
    },
    SetRepeat {
        repeat: Repeat,
    },
    /// Only where [`Playback::crossfade`](crate::Playback::crossfade) is known.
    SetCrossfade {
        crossfade: bool,
    },
    /// Makes this room follow `leader`.
    Join {
        leader: OutputId,
    },
    Leave,
    /// Pauses after `minutes`.
    StartSleepTimer {
        minutes: NonZeroU16,
    },
    CancelSleepTimer,
    /// Goes to a track of the queue, counted from 1. `version` is that of the
    /// [`Queue`](crate::Queue) it was seen in.
    PlayFromQueue {
        position: NonZeroU32,
        version: u32,
    },
    RemoveFromQueue {
        position: NonZeroU32,
        version: u32,
    },
    /// Puts a track in front of the one at `before`, or at the end when that is one more than there
    /// are.
    MoveInQueue {
        position: NonZeroU32,
        before: NonZeroU32,
        version: u32,
    },
    ClearQueue,
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRACK: &str = "spotify:track:4uLU6hMCjMI75M1A2tKUQC";

    fn parse(action: &str) -> Result<Command, serde_json::Error> {
        serde_json::from_str(&format!(
            r#"{{"output":"sonos:RINCON_1","action":{action}}}"#
        ))
    }

    #[test]
    fn play_needs_only_media() {
        let command = parse(&format!(r#"{{"type":"play","media":["{TRACK}"]}}"#)).unwrap();
        assert_eq!(command.output().to_string(), "sonos:RINCON_1");
        assert!(matches!(
            command.action(),
            Action::Play { profile: None, mode: PlayMode::Now, media, within: None } if media.as_slice().len() == 1
        ));
    }

    #[test]
    fn every_action_round_trips() {
        for action in [
            &format!(r#"{{"type":"play","media":["{TRACK}"],"profile":"kids","mode":"next"}}"#),
            &format!(
                r#"{{"type":"play","media":["{TRACK}"],"profile":null,"mode":"now",
                    "within":{{"of":"{TRACK}","position":4,"length":9}}}}"#
            ),
            r#"{"type":"resume"}"#,
            r#"{"type":"pause"}"#,
            r#"{"type":"next"}"#,
            r#"{"type":"previous"}"#,
            r#"{"type":"seek","position_ms":5}"#,
            r#"{"type":"set_volume","volume":20}"#,
            r#"{"type":"set_muted","muted":true}"#,
            r#"{"type":"set_shuffle","shuffle":true}"#,
            r#"{"type":"set_repeat","repeat":"one"}"#,
            r#"{"type":"set_crossfade","crossfade":true}"#,
            r#"{"type":"join","leader":"sonos:RINCON_2"}"#,
            r#"{"type":"leave"}"#,
            r#"{"type":"start_sleep_timer","minutes":30}"#,
            r#"{"type":"cancel_sleep_timer"}"#,
            r#"{"type":"play_from_queue","position":3,"version":9}"#,
            r#"{"type":"remove_from_queue","position":3,"version":9}"#,
            r#"{"type":"move_in_queue","position":3,"before":1,"version":9}"#,
            r#"{"type":"clear_queue"}"#,
        ] {
            let command = parse(action).unwrap();
            let json = serde_json::to_value(command.action()).unwrap();
            assert_eq!(
                json,
                serde_json::from_str::<serde_json::Value>(action).unwrap()
            );
        }
    }

    #[test]
    fn mistakes_are_errors() {
        for action in [
            &format!(r#"{{"type":"play","media":["{TRACK}"],"profil":"kids"}}"#),
            &format!(r#"{{"type":"play","media":["{TRACK}"],"mod":"last"}}"#),
            r#"{"type":"play","media":[]}"#,
            r#"{"type":"set_volume","volume":180}"#,
            r#"{"type":"start_sleep_timer","minute":30}"#,
            r#"{"type":"start_sleep_timer","minutes":0}"#,
            r#"{"type":"start_sleep_timer","minutes":1440}"#,
            r#"{"type":"play_from_queue","position":0,"version":9}"#,
            r#"{"type":"remove_from_queue","position":1}"#,
            r#"{"type":"move_in_queue","position":1,"before":0,"version":9}"#,
            r#"{"type":"join","leader":"sonos:RINCON_1"}"#,
            r#"{"type":"explode"}"#,
        ] {
            assert!(parse(action).is_err(), "{action}");
        }
        let extra = r#"{"output":"local","action":{"type":"pause"},"profile":"kids"}"#;
        assert!(serde_json::from_str::<Command>(extra).is_err());
    }

    #[test]
    fn a_queue_has_a_limit() {
        let media = vec![TRACK.parse().unwrap(); MAX_MEDIA + 1];
        assert_eq!(
            MediaList::try_from(media),
            Err(InvalidCommand::MediaCount(MAX_MEDIA + 1))
        );
    }
}
