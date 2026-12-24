//! What search and libraries show.

use std::num::NonZeroU32;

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
    /// Only playlists have one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<Order>,
}

/// Where the tracks of a playlist are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Order {
    /// The position of each track, counted from 0. What nothing can play is not shown, so there may
    /// be gaps.
    pub places: Vec<u32>,
    /// What a [`Rearrangement`] has to name. Only the first part has one, and only when the account
    /// may change the playlist.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

/// Puts the track at `position` of a playlist in front of the one at `before`, both counted from 0.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rearrangement {
    pub playlist: MediaUri,
    pub position: u32,
    pub before: u32,
    pub version: String,
}

/// Where the track at `place` is after the one at `from` was put in front of the one at `before`.
pub(crate) const fn place_after(place: u32, from: u32, before: u32) -> u32 {
    if place == from {
        if before > from { before - 1 } else { before }
    } else if from < place && place < before {
        place - 1
    } else if before <= place && place < from {
        place + 1
    } else {
        place
    }
}

/// Puts the item at `from` in front of the one at `before`, if that changes anything.
pub(crate) fn rearrange<T>(items: &mut Vec<T>, from: usize, before: usize) -> bool {
    let is_change = before != from && before != from + 1;
    if !is_change || from >= items.len() || before > items.len() {
        return false;
    }
    let item = items.remove(from);
    items.insert(if before > from { before - 1 } else { before }, item);
    true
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
    /// Whether tracks can be put in another order. Not while a list is still being added: it grows
    /// behind its last track, wherever that is.
    pub const fn can_rearrange(&self) -> bool {
        !self.read_only && self.coming == 0
    }

    /// The queue after [`MoveInQueue`](crate::Action::MoveInQueue), to show until the speaker tells.
    /// `None` when nothing changes.
    #[must_use]
    pub fn rearranged(&self, position: NonZeroU32, before: NonZeroU32) -> Option<Self> {
        let index = |position: NonZeroU32| usize::try_from(position.get() - 1).ok();
        let mut items = self.items.clone();
        rearrange(&mut items, index(position)?, index(before)?).then(|| Self {
            items,
            current: self
                .current
                .map(|current| place_after(current, position.get(), before.get())),
            // Every change raises it by one. If this is wrong, the speaker refuses the next one.
            version: self.version.wrapping_add(1),
            ..*self
        })
    }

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

#[cfg(test)]
mod tests {
    use super::*;

    fn queue(titles: &str, current: u32) -> Queue {
        let item = |title: char| Item {
            uri: None,
            title: title.into(),
            artist: String::new(),
            album: String::new(),
            art_url: None,
            duration_ms: None,
        };
        Queue {
            items: titles.chars().map(item).collect(),
            current: Some(current),
            version: 7,
            ..Queue::default()
        }
    }

    #[test]
    fn a_queue_keeps_its_current_track_when_others_move() {
        for (current, position, before, titles, now) in [
            (1, 4, 2, "adbc", 1),
            (3, 1, 5, "bcda", 2),
            (3, 4, 1, "dabc", 4),
            (2, 2, 4, "acbd", 3),
            (2, 2, 1, "bacd", 1),
            (4, 1, 3, "bacd", 4),
        ] {
            let (position, before) = (position.try_into().unwrap(), before.try_into().unwrap());
            let after = queue("abcd", current).rearranged(position, before);
            let expected = Queue {
                version: 8,
                ..queue(titles, now)
            };
            assert_eq!(after, Some(expected), "{position} before {before}");
        }
    }

    #[test]
    fn a_move_to_the_same_place_or_nowhere_is_none() {
        for (position, before) in [(2, 2), (2, 3), (5, 1), (1, 6)] {
            let (position, before) = (position.try_into().unwrap(), before.try_into().unwrap());
            assert_eq!(queue("abcd", 1).rearranged(position, before), None);
        }
    }

    #[test]
    fn a_queue_that_grows_stays_in_order() {
        assert!(queue("abcd", 1).can_rearrange());
        let growing = Queue {
            coming: 3,
            ..queue("abcd", 1)
        };
        assert!(!growing.can_rearrange());
        let foreign = Queue {
            read_only: true,
            ..queue("abcd", 1)
        };
        assert!(!foreign.can_rearrange());
    }
}
