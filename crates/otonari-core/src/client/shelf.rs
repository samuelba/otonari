//! Lists from somebody's library, kept so that going back is instant.

use std::collections::{BTreeMap, VecDeque};

use super::PLAYS_AT_MOST;
use crate::catalog::{place_after, rearrange};
use crate::{
    Answer, Entry, Item, MediaKind, MediaUri, Order, Page, ProfileId, Query, Rearrangement, Within,
};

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
    /// Where the part starts that is loaded. Other answers are out of date.
    asked: u32,
    pub error: Option<String>,
    /// `None` while it is loaded from the start.
    loaded: Option<u64>,
    /// Counts how often the tracks were replaced.
    edition: u32,
    order: Option<Order>,
    /// Spotify has not confirmed the last change of the order yet.
    rearranging: bool,
    /// Changes that are shown, but were not sent yet: each has to name the version before it.
    waiting: VecDeque<(u32, u32)>,
}

impl List {
    /// Another one means that each row may be another track.
    pub const fn edition(&self) -> u32 {
        self.edition
    }

    /// Whether its tracks can be put in another order.
    pub fn can_rearrange(&self) -> bool {
        self.order
            .as_ref()
            .is_some_and(|order| order.version.is_some() && order.places.len() == self.tracks.len())
    }

    /// Puts the track in row `from` in front of the one in row `before`. Returns where they are in
    /// the whole playlist.
    fn rearrange(&mut self, from: usize, before: usize) -> Option<(u32, u32)> {
        if !self.can_rearrange() {
            return None;
        }
        let order = self.order.as_mut()?;
        let position = *order.places.get(from)?;
        let end = order.places.last()? + 1;
        let next = order.places.get(before).copied().unwrap_or(end);
        if !rearrange(&mut self.tracks, from, before) {
            return None;
        }
        for place in &mut order.places {
            *place = place_after(*place, position, next);
        }
        order.places.sort_unstable();
        Some((position, next))
    }

    fn next_change(&mut self, playlist: &MediaUri) -> Option<Rearrangement> {
        let version = self.order.as_ref()?.version.clone()?;
        let (position, before) = self.waiting.pop_front()?;
        self.rearranging = true;
        Some(Rearrangement {
            playlist: playlist.clone(),
            position,
            before,
            version,
        })
    }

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
        if list.loading || list.rearranging || is_fresh {
            return false;
        }
        list.loading = true;
        list.asked = 0;
        list.loaded = None;
        list.error = None;
        true
    }

    /// The offset of the next part, if there is one and nobody loads it yet.
    pub fn more(&mut self, profile: &ProfileId, shelf: &Shelf) -> Option<u32> {
        let list = self.entry(profile, shelf);
        let next = list.next.filter(|_| !list.loading)?;
        list.loading = true;
        list.asked = next;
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
        // Otherwise it was forgotten or changed on the way.
        let Some(list) = list.filter(|list| list.loading && list.asked == offset) else {
            return;
        };
        list.loading = false;
        match answer {
            Ok(Answer::Tracks(mut page)) => {
                let order = page.order.take();
                match (&mut list.order, order) {
                    (Some(known), Some(more)) if offset > 0 => known.places.extend(more.places),
                    (known, order) => *known = order,
                }
                if offset == 0 {
                    list.edition = list.edition.wrapping_add(1);
                }
                list.next = put(&mut list.tracks, offset, page);
            }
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

    /// Puts the track in row `from` of a playlist in front of the one in row `before`. Shows it at
    /// once, and returns what to ask Spotify for, unless another change has to be confirmed first.
    /// The answer goes to [`rearranged`](Self::rearranged).
    pub fn rearrange(
        &mut self,
        profile: &ProfileId,
        shelf: &Shelf,
        from: usize,
        before: usize,
    ) -> Option<Rearrangement> {
        let Shelf::Tracks(playlist) = shelf else {
            return None;
        };
        let list = self.0.get_mut(&(profile.clone(), shelf.clone()))?;
        let change = list.rearrange(from, before)?;
        list.waiting.push_back(change);
        if list.loaded.is_none() {
            // It is being loaded again, and would come back in the old order.
            list.loading = false;
        }
        if list.rearranging {
            return None;
        }
        list.next_change(playlist)
    }

    /// Notes the version Spotify gave the new order, and returns what to ask for next. After an
    /// error the list has to be opened again: what it shows is wrong.
    pub fn rearranged(
        &mut self,
        profile: &ProfileId,
        shelf: &Shelf,
        version: Option<String>,
    ) -> Option<Rearrangement> {
        let Shelf::Tracks(playlist) = shelf else {
            return None;
        };
        let list = self.0.get_mut(&(profile.clone(), shelf.clone()));
        let list = list.filter(|list| list.rearranging)?;
        list.rearranging = false;
        if version.is_none() {
            list.waiting.clear();
            list.loaded = None;
            // The next part would be added to the wrong order.
            list.loading = false;
        }
        list.order.as_mut()?.version = version;
        list.next_change(playlist)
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
        Answer::Tracks(Page {
            items,
            next,
            order: None,
        })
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

    /// Tracks called `a`, `b` and so on at `places` of a playlist.
    fn part(titles: &str, places: &[u32], version: Option<&str>, next: Option<u32>) -> Answer {
        let Answer::Tracks(mut page) = page(titles.len(), next) else {
            unreachable!()
        };
        for (item, title) in page.items.iter_mut().zip(titles.chars()) {
            item.title = title.into();
        }
        page.order = Some(Order {
            places: places.to_vec(),
            version: version.map(Into::into),
        });
        Answer::Tracks(page)
    }

    fn mix() -> (ProfileId, Shelf, Shelves) {
        let sam: ProfileId = "sam".parse().unwrap();
        let uri = "spotify:playlist:4uLU6hMCjMI75M1A2tKUQC".parse().unwrap();
        let shelf = Shelf::Tracks(uri);
        let mut shelves = Shelves::default();
        assert!(shelves.open(&sam, &shelf, 0));
        // Something that cannot be played is at 1 and at 3.
        let first = part("abc", &[0, 2, 4], Some("v1"), Some(5));
        shelves.loaded(&sam, &shelf, 0, Ok(first), 0);
        (sam, shelf, shelves)
    }

    fn titles(shelves: &Shelves, sam: &ProfileId, shelf: &Shelf) -> String {
        let list = shelves.get(Some(sam), shelf).unwrap();
        list.tracks.iter().map(|item| &*item.title).collect()
    }

    #[test]
    fn a_playlist_is_rearranged_around_what_is_not_shown() {
        let (sam, shelf, mut shelves) = mix();
        let steps = [
            (2, 0, "cab", (4, 0)),
            // Now c is at 0, a at 1 and b at 3.
            (0, 3, "abc", (0, 4)),
            (1, 0, "bac", (2, 0)),
        ];
        for (step, (from, before, shown, asked)) in steps.into_iter().enumerate() {
            let change = shelves.rearrange(&sam, &shelf, from, before).unwrap();
            assert_eq!((change.position, change.before), asked, "{shown}");
            assert_eq!(change.version, format!("v{}", step + 1));
            assert_eq!(titles(&shelves, &sam, &shelf), shown);
            let version = Some(format!("v{}", step + 2));
            shelves.rearranged(&sam, &shelf, version);
        }
    }

    #[test]
    fn a_playlist_can_be_rearranged_across_its_parts() {
        let (sam, shelf, mut shelves) = mix();
        assert_eq!(shelves.more(&sam, &shelf), Some(5));
        // Dropped while the next part is on its way.
        shelves.rearrange(&sam, &shelf, 0, 1);
        shelves.rearrange(&sam, &shelf, 0, 2).unwrap();
        shelves.rearranged(&sam, &shelf, Some("v2".into()));
        shelves.loaded(&sam, &shelf, 5, Ok(part("de", &[5, 7], None, None)), 0);
        assert_eq!(titles(&shelves, &sam, &shelf), "bacde");
        let change = shelves.rearrange(&sam, &shelf, 0, 5).unwrap();
        assert_eq!((change.before, &*change.version), (8, "v2"));
    }

    #[test]
    fn one_change_follows_the_other() {
        let (sam, shelf, mut shelves) = mix();
        shelves.rearrange(&sam, &shelf, 2, 0).unwrap();
        assert_eq!(shelves.rearrange(&sam, &shelf, 0, 3), None, "it waits");
        assert_eq!(titles(&shelves, &sam, &shelf), "abc", "but is shown");
        assert!(!shelves.open(&sam, &shelf, 10 * FRESH_MS), "not in between");
        let next = shelves.rearranged(&sam, &shelf, Some("v2".into())).unwrap();
        assert_eq!((next.position, next.before, &*next.version), (0, 4, "v2"));
        assert_eq!(shelves.rearranged(&sam, &shelf, Some("v3".into())), None);
        let next = shelves.rearrange(&sam, &shelf, 1, 0).unwrap();
        assert_eq!(next.version, "v3");
    }

    #[test]
    fn after_a_mistake_spotify_knows_the_order() {
        let (sam, shelf, mut shelves) = mix();
        assert_eq!(shelves.more(&sam, &shelf), Some(5));
        shelves.rearrange(&sam, &shelf, 2, 0).unwrap();
        shelves.rearrange(&sam, &shelf, 2, 0);
        assert_eq!(shelves.rearranged(&sam, &shelf, None), None);
        assert!(!shelves.get(Some(&sam), &shelf).unwrap().can_rearrange());
        assert!(shelves.open(&sam, &shelf, 0));
        let late = part("de", &[5, 7], None, None);
        shelves.loaded(&sam, &shelf, 5, Ok(late), 0);
        let again = part("abc", &[0, 1, 2], Some("v1"), None);
        shelves.loaded(&sam, &shelf, 0, Ok(again), 0);
        assert_eq!(titles(&shelves, &sam, &shelf), "abc");
        assert!(shelves.get(Some(&sam), &shelf).unwrap().can_rearrange());
    }

    #[test]
    fn an_old_answer_does_not_undo_a_change() {
        let (sam, shelf, mut shelves) = mix();
        assert!(shelves.open(&sam, &shelf, FRESH_MS));
        shelves.rearrange(&sam, &shelf, 2, 0).unwrap();
        let old = part("abc", &[0, 2, 4], Some("v1"), Some(5));
        shelves.loaded(&sam, &shelf, 0, Ok(old.clone()), FRESH_MS);
        assert_eq!(titles(&shelves, &sam, &shelf), "cab");
        assert_eq!(shelves.more(&sam, &shelf), Some(5));
        shelves.loaded(&sam, &shelf, 0, Ok(old), FRESH_MS);
        assert_eq!(titles(&shelves, &sam, &shelf), "cab");
    }

    #[test]
    fn only_replaced_tracks_are_another_edition() {
        let (sam, shelf, mut shelves) = mix();
        let edition = |shelves: &Shelves| shelves.get(Some(&sam), &shelf).unwrap().edition();
        let first = edition(&shelves);
        shelves.rearrange(&sam, &shelf, 2, 0).unwrap();
        shelves.rearranged(&sam, &shelf, Some("v2".into()));
        assert_eq!(shelves.more(&sam, &shelf), Some(5));
        shelves.loaded(&sam, &shelf, 5, Ok(part("d", &[5], None, None)), 0);
        assert_eq!(edition(&shelves), first);
        assert!(shelves.open(&sam, &shelf, FRESH_MS));
        let new = part("xabc", &[0, 1, 3, 5], Some("v3"), None);
        shelves.loaded(&sam, &shelf, 0, Ok(new), FRESH_MS);
        assert_ne!(edition(&shelves), first);
    }

    #[test]
    fn only_playlists_of_ones_own_can_be_rearranged() {
        let (sam, shelf, mut shelves) = mix();
        assert!(shelves.open(&sam, &shelf, FRESH_MS));
        let foreign = part("abc", &[0, 1, 2], None, None);
        shelves.loaded(&sam, &shelf, 0, Ok(foreign), 0);
        assert_eq!(shelves.rearrange(&sam, &shelf, 2, 0), None);
        assert!(shelves.open(&sam, &Shelf::Liked, 0));
        shelves.loaded(&sam, &Shelf::Liked, 0, Ok(page(3, None)), 0);
        assert_eq!(shelves.rearrange(&sam, &Shelf::Liked, 2, 0), None);
    }
}
