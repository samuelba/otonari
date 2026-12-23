//! Lists from somebody's library, kept so that going back is instant.

use std::collections::BTreeMap;

use super::PLAYS_AT_MOST;
use crate::{Answer, Entry, Item, MediaKind, MediaUri, Page, ProfileId, Query, Within};

/// Older lists are loaded again when they are opened, but shown until then.
const FRESH_MS: u64 = 5 * 60 * 1000;

/// What the first page shows.
pub const HOME: [Shelf; 4] = [
    Shelf::Recent,
    Shelf::Playlists,
    Shelf::TopTracks,
    Shelf::TopArtists,
];

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Shelf {
    Recent,
    TopTracks,
    TopArtists,
    Liked,
    Albums,
    Playlists,
    /// What is on an album or a playlist.
    Tracks(MediaUri),
    AlbumsOf(MediaUri),
}

impl Shelf {
    /// What is behind an album, a playlist or an artist.
    pub fn of(uri: &MediaUri) -> Self {
        match uri.kind() {
            MediaKind::Artist => Self::AlbumsOf(uri.clone()),
            _ => Self::Tracks(uri.clone()),
        }
    }

    pub fn query(&self, offset: u32) -> Query {
        match self.clone() {
            Self::Recent => Query::RecentTracks,
            Self::TopTracks => Query::TopTracks,
            Self::TopArtists => Query::TopArtists,
            Self::Liked => Query::LikedTracks { offset },
            Self::Albums => Query::SavedAlbums { offset },
            Self::Playlists => Query::Playlists { offset },
            Self::Tracks(of) => Query::Tracks { of, offset },
            Self::AlbumsOf(artist) => Query::ArtistAlbums { artist, offset },
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct List {
    pub tracks: Vec<Item>,
    pub entries: Vec<Entry>,
    /// Where the next part starts.
    pub next: Option<u32>,
    pub loading: bool,
    pub error: Option<String>,
    loaded: Option<u64>,
}

impl List {
    /// What plays after track `start` of `shelf` was pressed, and where that comes from if the
    /// whole of it is known.
    pub fn from(&self, shelf: &Shelf, start: usize) -> (Vec<MediaUri>, Option<Within>) {
        let media = self.tracks.iter().skip(start);
        let media = media.filter_map(|item| item.uri.clone());
        let media = media.take(PLAYS_AT_MOST).collect();
        let length = self.next.is_none().then_some(self.tracks.len());
        let count = |number: usize| u32::try_from(number).ok();
        let within = match (shelf, length.and_then(count), count(start)) {
            (Shelf::Tracks(of), Some(length), Some(position)) => Some(Within {
                of: of.clone(),
                position,
                length,
            }),
            _ => None,
        };
        (media, within)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Shelves(BTreeMap<(ProfileId, Shelf), List>);

impl Shelves {
    pub fn get(&self, profile: Option<&ProfileId>, shelf: &Shelf) -> Option<&List> {
        self.0.get(&(profile?.clone(), shelf.clone()))
    }

    /// Whether `shelf` has to be loaded now. Notes that it is.
    pub fn open(&mut self, profile: &ProfileId, shelf: &Shelf, now_ms: u64) -> bool {
        let list = self.entry(profile, shelf);
        let is_fresh = list.loaded.is_some_and(|loaded| now_ms < loaded + FRESH_MS);
        if list.loading || is_fresh {
            return false;
        }
        list.loading = true;
        list.error = None;
        true
    }

    /// The offset of the next part, if there is one and nobody loads it yet.
    pub fn more(&mut self, profile: &ProfileId, shelf: &Shelf) -> Option<u32> {
        let list = self.entry(profile, shelf);
        let next = list.next.filter(|_| !list.loading)?;
        list.loading = true;
        list.error = None;
        Some(next)
    }

    pub fn loaded(
        &mut self,
        profile: &ProfileId,
        shelf: &Shelf,
        offset: u32,
        answer: Result<Answer, String>,
        now_ms: u64,
    ) {
        let list = self.0.get_mut(&(profile.clone(), shelf.clone()));
        // Otherwise it was forgotten on the way.
        let Some(list) = list.filter(|list| list.loading) else {
            return;
        };
        list.loading = false;
        match answer {
            Ok(Answer::Tracks(page)) => list.next = put(&mut list.tracks, offset, page),
            Ok(Answer::Entries(page)) => list.next = put(&mut list.entries, offset, page),
            Ok(_) => {}
            Err(error) => {
                list.error = Some(error);
                return;
            }
        }
        if offset == 0 {
            list.loaded = Some(now_ms);
        }
    }

    /// After something was added to or removed from the library.
    pub fn outdated(&mut self, profile: &ProfileId, shelf: &Shelf) {
        self.entry(profile, shelf).loaded = None;
    }

    /// After `profile` logged in or out: another account has another library.
    pub fn forget(&mut self, profile: &ProfileId) {
        self.0.retain(|(owner, _), _| owner != profile);
    }

    fn entry(&mut self, profile: &ProfileId, shelf: &Shelf) -> &mut List {
        self.0.entry((profile.clone(), shelf.clone())).or_default()
    }
}

fn put<T>(all: &mut Vec<T>, offset: u32, page: Page<T>) -> Option<u32> {
    if offset == 0 {
        all.clear();
    }
    all.extend(page.items);
    page.next
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(count: usize, next: Option<u32>) -> Answer {
        let item = Item {
            uri: None,
            title: "Song".into(),
            artist: String::new(),
            album: String::new(),
            art_url: None,
            duration_ms: None,
        };
        let items = vec![item; count];
        Answer::Tracks(Page { items, next })
    }

    #[test]
    fn lists_grow_and_are_loaded_once() {
        let sam: ProfileId = "sam".parse().unwrap();
        let mut shelves = Shelves::default();
        let shelf = Shelf::Liked;
        assert!(shelves.open(&sam, &shelf, 0));
        assert!(!shelves.open(&sam, &shelf, 0), "already on its way");
        assert_eq!(shelves.more(&sam, &shelf), None);
        shelves.loaded(&sam, &shelf, 0, Ok(page(2, Some(2))), 0);
        assert!(!shelves.open(&sam, &shelf, 0), "still fresh");
        assert_eq!(shelves.more(&sam, &shelf), Some(2));
        assert_eq!(shelves.more(&sam, &shelf), None);
        shelves.loaded(&sam, &shelf, 2, Ok(page(1, None)), 0);
        let list = shelves.get(Some(&sam), &shelf).unwrap();
        assert_eq!((list.tracks.len(), list.next), (3, None));
        shelves.outdated(&sam, &shelf);
        assert!(shelves.open(&sam, &shelf, 0));
        shelves.loaded(&sam, &shelf, 0, Err("no".into()), 0);
        let list = shelves.get(Some(&sam), &shelf).unwrap();
        assert_eq!(list.tracks.len(), 3, "an error hides nothing");
        assert!(shelves.open(&sam, &shelf, 0));
        assert!(shelves.get(None, &shelf).is_none());
    }

    #[test]
    fn a_missing_part_can_be_asked_for_again() {
        let sam: ProfileId = "sam".parse().unwrap();
        let mut shelves = Shelves::default();
        let shelf = Shelf::Liked;
        assert!(shelves.open(&sam, &shelf, 0));
        shelves.loaded(&sam, &shelf, 0, Ok(page(2, Some(2))), 0);
        assert_eq!(shelves.more(&sam, &shelf), Some(2));
        shelves.loaded(&sam, &shelf, 2, Err("offline".into()), 0);
        assert!(shelves.get(Some(&sam), &shelf).unwrap().error.is_some());
        assert_eq!(shelves.more(&sam, &shelf), Some(2));
        assert_eq!(shelves.get(Some(&sam), &shelf).unwrap().error, None);
    }

    #[test]
    fn old_lists_are_loaded_again() {
        let sam: ProfileId = "sam".parse().unwrap();
        let mut shelves = Shelves::default();
        assert!(shelves.open(&sam, &Shelf::Liked, 0));
        shelves.loaded(&sam, &Shelf::Liked, 0, Ok(page(1, None)), 10);
        assert!(!shelves.open(&sam, &Shelf::Liked, 9 + FRESH_MS));
        assert!(shelves.open(&sam, &Shelf::Liked, 10 + FRESH_MS));
    }

    #[test]
    fn only_a_complete_list_says_where_a_track_is() {
        let uri: MediaUri = "spotify:track:4uLU6hMCjMI75M1A2tKUQC".parse().unwrap();
        let album: MediaUri = "spotify:album:4uLU6hMCjMI75M1A2tKUQC".parse().unwrap();
        let Answer::Tracks(mut page) = page(3, None) else {
            unreachable!()
        };
        page.items[2].uri = Some(uri.clone());
        let mut list = List {
            tracks: page.items,
            ..List::default()
        };
        let within = Within {
            of: album.clone(),
            position: 1,
            length: 3,
        };
        let shelf = Shelf::Tracks(album);
        assert_eq!(list.from(&shelf, 1), (vec![uri], Some(within)));
        assert_eq!(list.from(&Shelf::Liked, 1).1, None);
        list.next = Some(3);
        assert_eq!(list.from(&shelf, 1).1, None);
    }

    #[test]
    fn another_login_starts_with_nothing() {
        let sam: ProfileId = "sam".parse().unwrap();
        let mut shelves = Shelves::default();
        assert!(shelves.open(&sam, &Shelf::Liked, 0));
        shelves.forget(&sam);
        shelves.loaded(&sam, &Shelf::Liked, 0, Ok(page(2, None)), 0);
        assert!(shelves.get(Some(&sam), &Shelf::Liked).is_none());
    }
}
