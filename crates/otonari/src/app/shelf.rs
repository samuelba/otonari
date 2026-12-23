//! Lists from somebody's library, kept so that going back is instant.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use otonari_core::{Answer, Entry, Item, MediaKind, MediaUri, Page, ProfileId, Query};

/// Older lists are loaded again when they are opened, but shown until then.
const FRESH: Duration = Duration::from_secs(5 * 60);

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
    loaded: Option<Instant>,
}

#[derive(Debug, Default)]
pub struct Shelves(BTreeMap<(ProfileId, Shelf), List>);

impl Shelves {
    pub fn get(&self, profile: Option<&ProfileId>, shelf: &Shelf) -> Option<&List> {
        self.0.get(&(profile?.clone(), shelf.clone()))
    }

    /// Whether `shelf` has to be loaded now. Notes that it is.
    pub fn open(&mut self, profile: &ProfileId, shelf: &Shelf) -> bool {
        let list = self.entry(profile, shelf);
        let is_fresh = list.loaded.is_some_and(|loaded| loaded.elapsed() < FRESH);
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
            list.loaded = Some(Instant::now());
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
        assert!(shelves.open(&sam, &shelf));
        assert!(!shelves.open(&sam, &shelf), "already on its way");
        assert_eq!(shelves.more(&sam, &shelf), None);
        shelves.loaded(&sam, &shelf, 0, Ok(page(2, Some(2))));
        assert!(!shelves.open(&sam, &shelf), "still fresh");
        assert_eq!(shelves.more(&sam, &shelf), Some(2));
        assert_eq!(shelves.more(&sam, &shelf), None);
        shelves.loaded(&sam, &shelf, 2, Ok(page(1, None)));
        let list = shelves.get(Some(&sam), &shelf).unwrap();
        assert_eq!((list.tracks.len(), list.next), (3, None));
        shelves.outdated(&sam, &shelf);
        assert!(shelves.open(&sam, &shelf));
        shelves.loaded(&sam, &shelf, 0, Err("no".into()));
        let list = shelves.get(Some(&sam), &shelf).unwrap();
        assert_eq!(list.tracks.len(), 3, "an error hides nothing");
        assert!(shelves.open(&sam, &shelf));
        assert!(shelves.get(None, &shelf).is_none());
    }

    #[test]
    fn a_missing_part_can_be_asked_for_again() {
        let sam: ProfileId = "sam".parse().unwrap();
        let mut shelves = Shelves::default();
        let shelf = Shelf::Liked;
        assert!(shelves.open(&sam, &shelf));
        shelves.loaded(&sam, &shelf, 0, Ok(page(2, Some(2))));
        assert_eq!(shelves.more(&sam, &shelf), Some(2));
        shelves.loaded(&sam, &shelf, 2, Err("offline".into()));
        assert!(shelves.get(Some(&sam), &shelf).unwrap().error.is_some());
        assert_eq!(shelves.more(&sam, &shelf), Some(2));
        assert_eq!(shelves.get(Some(&sam), &shelf).unwrap().error, None);
    }

    #[test]
    fn another_login_starts_with_nothing() {
        let sam: ProfileId = "sam".parse().unwrap();
        let mut shelves = Shelves::default();
        assert!(shelves.open(&sam, &Shelf::Liked));
        shelves.forget(&sam);
        shelves.loaded(&sam, &Shelf::Liked, 0, Ok(page(2, None)));
        assert!(shelves.get(Some(&sam), &Shelf::Liked).is_none());
    }
}
