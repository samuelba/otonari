//! What search and libraries show.

use serde::{Deserialize, Serialize};

use crate::{Item, MediaUri};

/// An album, artist or playlist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub uri: MediaUri,
    pub title: String,
    /// Who made it. Empty for artists.
    pub subtitle: String,
    pub art_url: Option<String>,
}

/// Part of a longer list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page<T> {
    pub items: Vec<T>,
    /// Where the next part starts. `None` at the end.
    pub next: Option<u32>,
}

/// What a room plays next.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Queue {
    pub items: Vec<Item>,
    /// The position of the current track, counted from 1.
    pub current: Option<u32>,
    /// Changes with the queue. Commands name it, so that they never hit another track.
    pub version: u32,
    /// Whether other apps may only look at it.
    #[serde(default)]
    pub read_only: bool,
    /// How many more are being added, one after the other.
    #[serde(default)]
    pub coming: usize,
}

impl Queue {
    /// How many songs are still missing, as a sentence to show.
    pub fn on_their_way(&self) -> Option<String> {
        match self.coming {
            0 => None,
            1 => Some("1 more is being added.".into()),
            many => Some(format!("{many} more are being added.")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SearchResults {
    pub tracks: Vec<Item>,
    pub albums: Vec<Entry>,
    pub artists: Vec<Entry>,
    pub playlists: Vec<Entry>,
}

/// What clients can ask about Spotify and somebody's library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "ask", rename_all = "snake_case", deny_unknown_fields)]
pub enum Query {
    Search {
        text: String,
        #[serde(default)]
        offset: u32,
    },
    LikedTracks {
        #[serde(default)]
        offset: u32,
    },
    SavedAlbums {
        #[serde(default)]
        offset: u32,
    },
    Playlists {
        #[serde(default)]
        offset: u32,
    },
    RecentTracks,
    TopTracks,
    TopArtists,
    /// What is on an album or a playlist.
    Tracks {
        of: MediaUri,
        #[serde(default)]
        offset: u32,
    },
    ArtistAlbums {
        artist: MediaUri,
        #[serde(default)]
        offset: u32,
    },
    AreSaved {
        media: Vec<MediaUri>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Found(SearchResults),
    Tracks(Page<Item>),
    Entries(Page<Entry>),
    Saved(Vec<bool>),
}
