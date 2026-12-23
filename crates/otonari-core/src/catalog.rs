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

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SearchResults {
    pub tracks: Vec<Item>,
    pub albums: Vec<Entry>,
    pub artists: Vec<Entry>,
    pub playlists: Vec<Entry>,
}
