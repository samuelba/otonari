//! What Soloist and its clients tell each other, as JSON.

use otonari_core::{Item, MediaUri, Repeat, Status};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Message {
    AuthState {
        logged_in: bool,
        #[serde(default)]
        is_active: bool,
    },
    PlaybackState {
        status: Sound,
        #[serde(default)]
        item: Option<Entity>,
        #[serde(default)]
        position: Position,
        volume: Option<f64>,
        is_active: Option<bool>,
        #[serde(default)]
        options: Options,
    },
    TrackChanged {
        item: Entity,
    },
    PlaybackChanged {
        status: Sound,
    },
    VolumeChanged {
        volume: f64,
    },
    DeviceChanged {
        is_active: bool,
    },
    OptionsChanged {
        options: Options,
    },
    PositionSync {
        position: Position,
    },
    QueueChanged {
        #[serde(default)]
        upcoming: Vec<Queued>,
    },
    CommandResult {
        command: String,
    },
    Error {
        message: String,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sound {
    Playing,
    Paused,
    Buffering,
    #[default]
    #[serde(other)]
    Idle,
}

impl From<Sound> for Status {
    fn from(sound: Sound) -> Self {
        match sound {
            Sound::Playing => Self::Playing,
            Sound::Paused => Self::Paused,
            Sound::Buffering => Self::Loading,
            Sound::Idle => Self::Stopped,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct Position {
    pub position_ms: f64,
    pub timestamp_ms: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Options {
    pub shuffle: bool,
    repeat: String,
}

impl Options {
    pub fn repeat(&self) -> Repeat {
        match self.repeat.as_str() {
            "track" => Repeat::One,
            "context" => Repeat::All,
            _ => Repeat::Off,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Queued {
    item: Entity,
}

impl Queued {
    /// `None` while Soloist does not know the title yet.
    pub fn item(self) -> Option<Item> {
        self.item.item().filter(|item| !item.title.is_empty())
    }
}

/// A track, an episode, or what they belong to.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct Entity {
    uri: String,
    decorations: Decorations,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
struct Decorations {
    identity: Identity,
    visual_identity: Pictures,
    parent: Option<Box<Link>>,
    creators: Vec<Link>,
    playback: Length,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
struct Identity {
    name: String,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
struct Pictures {
    cover: Vec<Picture>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct Picture {
    url: String,
    #[serde(default)]
    size: String,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
struct Link {
    entity: Entity,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
struct Length {
    duration_ms: Option<f64>,
}

impl Entity {
    /// `None` when nothing is loaded.
    pub fn item(self) -> Option<Item> {
        let uri: Option<MediaUri> = self.uri.parse().ok();
        let own = self.decorations;
        if uri.is_none() && own.identity.name.is_empty() {
            return None;
        }
        let parent = own.parent.map(|parent| parent.entity.decorations);
        let parent = parent.unwrap_or_default();
        let artists = own.creators.into_iter();
        let artists = artists.map(|artist| artist.entity.decorations.identity.name);
        let artists: Vec<_> = artists.filter(|name| !name.is_empty()).collect();
        Some(Item {
            uri,
            title: own.identity.name,
            artist: artists.join(", "),
            album: parent.identity.name,
            art_url: own
                .visual_identity
                .best()
                .or_else(|| parent.visual_identity.best()),
            duration_ms: own.playback.duration_ms.map(whole),
        })
    }
}

impl Pictures {
    fn best(self) -> Option<String> {
        let rank = |picture: &Picture| match picture.size.as_str() {
            "large" => 3,
            "default" => 2,
            "xlarge" => 1,
            _ => 0,
        };
        let covers = self.cover.into_iter();
        covers.max_by_key(rank).map(|picture| picture.url)
    }
}

/// JSON has no whole numbers, and Soloist may send a fraction.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // `as` stays within the limits
pub fn whole(number: f64) -> u64 {
    number.max(0.0) as u64
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Play(Option<MediaUri>),
    Pause,
    Next,
    Previous,
    Seek(u64),
    SetVolume(u8),
    SetShuffle(bool),
    RepeatContext(bool),
    RepeatTrack(bool),
    Enqueue(MediaUri),
    Activate,
}

impl Command {
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Play(_) => "play",
            Self::Pause => "pause",
            Self::Next => "skip_next",
            Self::Previous => "skip_prev",
            Self::Seek(_) => "seek",
            Self::SetVolume(_) => "set_volume",
            Self::SetShuffle(_) => "set_shuffle",
            Self::RepeatContext(_) => "set_repeat_context",
            Self::RepeatTrack(_) => "set_repeat_track",
            Self::Enqueue(_) => "add_to_queue",
            Self::Activate => "activate",
        }
    }

    pub fn json(&self) -> String {
        let mut json = match self {
            Self::Play(Some(uri)) | Self::Enqueue(uri) => json!({"uri": uri}),
            Self::Seek(position) => json!({"position_ms": position}),
            Self::SetVolume(volume) => json!({"volume": volume}),
            Self::SetShuffle(enabled)
            | Self::RepeatContext(enabled)
            | Self::RepeatTrack(enabled) => {
                json!({"enabled": enabled})
            }
            _ => json!({}),
        };
        json["type"] = Value::from("command");
        json["command"] = Value::from(self.name());
        json.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRACK: &str = "spotify:track:4uLU6hMCjMI75M1A2tKUQC";

    fn parse(json: Value) -> Message {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn a_track_brings_its_album_and_artists() {
        let named = |name: &str| json!({"entity": {"decorations": {"identity": {"name": name}}}});
        let message = parse(json!({"type": "track_changed", "item": {
            "uri": TRACK,
            "entity_type": "track",
            "decorations": {
                "identity": {"name": "Song"},
                "parent": {"entity": {"uri": "spotify:album:x", "decorations": {
                    "identity": {"name": "Album"},
                    "visual_identity": {"cover": [
                        {"url": "https://i.scdn.co/small", "size": "small"},
                        {"url": "https://i.scdn.co/large", "size": "large"},
                        {"url": "https://i.scdn.co/xlarge", "size": "xlarge"},
                    ]},
                }}},
                "creators": [named("One"), named(""), named("Two")],
                "playback": {"duration_ms": 1234.5, "content_ratings": ["explicit"]},
            },
        }}));
        let Message::TrackChanged { item } = message else {
            panic!("{message:?}");
        };
        let item = item.item().unwrap();
        assert_eq!(item.uri.unwrap().to_string(), TRACK);
        assert_eq!(
            (item.title.as_str(), item.album.as_str()),
            ("Song", "Album")
        );
        assert_eq!(item.artist, "One, Two");
        assert_eq!(item.art_url.unwrap(), "https://i.scdn.co/large");
        assert_eq!(item.duration_ms, Some(1234));
    }

    #[test]
    fn nothing_loaded_is_no_item() {
        assert!(Entity::default().item().is_none());
        let queued = parse(json!({"type": "queue_changed", "upcoming": [
            {"uid": "1", "source": "context", "item": {"uri": TRACK}},
        ]}));
        let Message::QueueChanged { upcoming } = queued else {
            panic!("{queued:?}");
        };
        assert!(upcoming.into_iter().all(|queued| queued.item().is_none()));
    }

    #[test]
    fn what_is_new_does_not_matter() {
        let unknown = json!({"type": "lyrics_changed", "lines": []});
        assert_eq!(parse(unknown), Message::Unknown);
        let changed = json!({"type": "playback_changed", "status": "rewinding"});
        let status = Sound::Idle;
        assert_eq!(parse(changed), Message::PlaybackChanged { status });
    }

    #[test]
    fn commands_carry_what_they_need() {
        let uri: MediaUri = TRACK.parse().unwrap();
        for (command, expected) in [
            (Command::Play(None), json!({"command": "play"})),
            (
                Command::Play(Some(uri.clone())),
                json!({"command": "play", "uri": TRACK}),
            ),
            (
                Command::Enqueue(uri),
                json!({"command": "add_to_queue", "uri": TRACK}),
            ),
            (
                Command::Seek(5),
                json!({"command": "seek", "position_ms": 5}),
            ),
            (
                Command::SetVolume(7),
                json!({"command": "set_volume", "volume": 7}),
            ),
            (
                Command::RepeatTrack(true),
                json!({"command": "set_repeat_track", "enabled": true}),
            ),
        ] {
            let mut expected = expected;
            expected["type"] = "command".into();
            assert_eq!(
                serde_json::from_str::<Value>(&command.json()).unwrap(),
                expected
            );
        }
    }
}
