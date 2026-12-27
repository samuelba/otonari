//! What an agent sends and gets. The comments are what it reads about them. It gets no more of
//! Spotify's content than it needs to choose.

use otonari_core::client::explain;
use otonari_core::{
    Entry, Item, Output, OutputId, PlayMode, Profile, Repeat, State, Status, Volume,
};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Search {
    /// Artist, song, album, mood or genre
    pub text: String,
    /// Whose Spotify account to search with. Anybody's when left out.
    pub person: Option<String>,
    /// How many results to skip, to see more. Spotify shows the first 1000.
    #[serde(default)]
    pub offset: u32,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Shelf {
    LikedSongs,
    /// What they played the most in the last months
    TopSongs,
    TopArtists,
    /// The artists they follow
    Artists,
    /// What they played last
    Recent,
    Playlists,
    Albums,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Library {
    pub what: Shelf,
    /// Whose library. Only needed when several people are logged in.
    pub person: Option<String>,
    /// `next` of the answer before, to see more
    #[serde(default)]
    pub offset: u32,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Inside {
    /// URI of an album, a playlist or an artist
    pub uri: String,
    /// Whose Spotify account to use. Only needed for somebody's private playlist.
    pub person: Option<String>,
    /// `next` of the answer before, to see more
    #[serde(default)]
    pub offset: u32,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum When {
    /// Replaces the queue and starts
    #[default]
    Now,
    /// After the current song
    Next,
    /// At the end of the queue
    Last,
}

impl From<When> for PlayMode {
    fn from(when: When) -> Self {
        match when {
            When::Now => Self::Now,
            When::Next => Self::Next,
            When::Last => Self::Last,
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Play {
    /// Name of the room
    pub room: String,
    /// Spotify URIs of songs, albums, playlists or artists, in order. At most 200.
    pub uris: Vec<String>,
    /// Whose Spotify account plays. Leave it out for a room that belongs to somebody.
    pub person: Option<String>,
    #[serde(default)]
    pub when: When,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Room {
    /// Name of the room
    pub room: String,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Control {
    Resume,
    Pause,
    Next,
    Previous,
    ShuffleOn,
    ShuffleOff,
    RepeatOff,
    RepeatAll,
    RepeatOne,
    Mute,
    Unmute,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Controlled {
    /// Name of the room
    pub room: String,
    pub action: Control,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Loudness {
    /// Name of the room. In a group, each room has its own volume.
    pub room: String,
    /// 0 to 100. Most rooms are comfortable between 10 and 30.
    #[schemars(range(min = 0, max = 100))]
    pub volume: u8,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Together {
    /// The room whose music goes on
    pub leader: String,
    /// The rooms that join it
    pub rooms: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Timer {
    /// Name of the room
    pub room: String,
    /// Pauses after so many minutes, at most 1439. 0 stops the timer.
    pub minutes: u16,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Song {
    pub title: String,
    pub artist: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uri: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u64>,
}

impl From<&Item> for Song {
    fn from(item: &Item) -> Self {
        Self {
            title: item.title.clone(),
            artist: item.artist.clone(),
            uri: item.uri.as_ref().map(ToString::to_string),
            seconds: item.duration_ms.map(|duration| duration / 1000),
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Collection {
    pub title: String,
    /// The artist of an album, or who made a playlist
    #[serde(skip_serializing_if = "String::is_empty")]
    pub by: String,
    pub uri: String,
}

impl From<&Entry> for Collection {
    fn from(entry: &Entry) -> Self {
        Self {
            title: entry.title.clone(),
            by: entry.subtitle.clone(),
            uri: entry.uri.to_string(),
        }
    }
}

#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct Found {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub songs: Vec<Song>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub albums: Vec<Collection>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub artists: Vec<Collection>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub playlists: Vec<Collection>,
    /// The offset to see more, if there is more
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<u32>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Person {
    pub name: String,
    /// Whether their library can be read and searched
    pub logged_in: bool,
    /// Whether Sonos rooms can play from their account
    pub plays_on_sonos: bool,
    /// Rooms get no louder than this while their account plays
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume_limit: Option<u8>,
}

impl From<&Profile> for Person {
    fn from(profile: &Profile) -> Self {
        Self {
            name: profile.name.clone(),
            logged_in: profile.has_spotify,
            plays_on_sonos: profile.has_sonos,
            volume_limit: profile.volume_cap.map(Volume::percent),
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct People {
    pub people: Vec<Person>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Sonos,
    SpotifyConnect,
    ThisComputer,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Place {
    pub name: String,
    /// Tells apart rooms with the same name. Works wherever a name does.
    pub id: String,
    pub kind: Kind,
    /// `stopped`, `loading`, `playing`, `paused` or `stalled`: Spotify says it plays, but nothing is
    /// heard until somebody presses play on the device itself
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub song: Option<Song>,
    pub volume: u8,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub muted: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub shuffle: bool,
    /// `all` or `one`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repeat: Option<&'static str>,
    /// Rooms that play the same
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub together_with: Vec<String>,
    /// Whose room it is. It plays from their account.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub belongs_to: Option<String>,
    /// Whose account plays right now
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plays_from: Option<String>,
    /// Why a song did not play a moment ago. Tell the listener.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// The last command does not show here yet. This may be from before it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub may_be_outdated: bool,
}

impl Place {
    pub fn new(state: &State, room: &Output) -> Self {
        let leader = state.leader(&room.id).unwrap_or(room);
        let playback = &leader.playback;
        let name = |id: &Option<_>| Some(state.profiles().get(id.as_ref()?)?.name.clone());
        let group = state.group(&leader.id).into_iter();
        let others = group.filter(|other| other.id != room.id);
        Self {
            name: room.name.clone(),
            id: room.id.to_string(),
            kind: match room.id {
                OutputId::Local => Kind::ThisComputer,
                OutputId::Sonos(_) => Kind::Sonos,
                OutputId::Connect(_) => Kind::SpotifyConnect,
            },
            status: match playback.status {
                Status::Stopped => "stopped",
                Status::Loading => "loading",
                Status::Playing => "playing",
                Status::Stalled => "stalled",
                Status::Paused => "paused",
            },
            song: playback.item.as_ref().map(Song::from),
            volume: room.volume.percent(),
            muted: room.muted,
            shuffle: playback.shuffle,
            repeat: match playback.repeat {
                Repeat::Off => None,
                Repeat::All => Some("all"),
                Repeat::One => Some("one"),
            },
            together_with: others.map(|other| other.name.clone()).collect(),
            belongs_to: name(&room.default_profile),
            plays_from: name(&playback.profile),
            problem: playback.trouble.as_ref().map(explain),
            may_be_outdated: false,
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Places {
    pub rooms: Vec<Place>,
}

#[allow(clippy::trivially_copy_pass_by_ref, reason = "serde wants it")]
const fn is_none(count: &usize) -> bool {
    *count == 0
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Queue {
    /// Which of the songs plays, counted from 1
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current: Option<u32>,
    /// From the current one on
    pub songs: Vec<Song>,
    /// How many more are in the queue
    pub more: usize,
    /// How many songs or albums of a long list are still being added, one every few seconds. Do not
    /// add them again.
    #[serde(skip_serializing_if = "is_none")]
    pub on_their_way: usize,
}
