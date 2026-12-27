//! Lists from somebody's library, kept so that going back is instant.

use std::collections::{BTreeMap, HashSet, VecDeque};

use super::PLAYS_AT_MOST;
use crate::catalog::{place_after, rearrange};
use crate::{
    Answer, Edit, Entry, Item, MediaKind, MediaUri, Mood, Order, Page, Period, PlaylistChange,
    ProfileId, Query, Step, Within,
};

/// Older lists are loaded again when they are opened, but shown until then.
const FRESH_MS: u64 = 5 * 60 * 1000;

/// What the first page shows.
pub const HOME: [Shelf; 4] = [
    Shelf::Recent,
    Shelf::Playlists,
    Shelf::Mix(Period::Months),
    Shelf::TopArtists,
];

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Shelf {
    Recent,
    /// What was played the most.
    Mix(Period),
    TopArtists,
    /// Playlists for a mood.
    Mood(Mood),
    /// Songs that go with a song or an artist.
    Station(MediaUri),
    Liked,
    Albums,
    Playlists,
    /// Whom somebody follows.
    Artists,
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
            Self::Mix(period) => Query::TopTracks { period },
            Self::Mood(mood) => Query::Mood { mood, offset },
            Self::Station(of) => Query::Station { of },
            Self::TopArtists => Query::TopArtists,
            Self::Liked => Query::LikedTracks { offset },
            Self::Albums => Query::SavedAlbums { offset },
            Self::Playlists => Query::Playlists { offset },
            Self::Artists => Query::FollowedArtists,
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
    /// Something changed since it was asked for, so the answer has to be asked for again.
    is_stale: bool,
    /// Counts how often the tracks were replaced.
    edition: u32,
    order: Option<Order>,
    /// Spotify has not confirmed the last change yet.
    changing: bool,
    /// Changes that are shown, but were not sent yet: each has to name the version before it.
    waiting: VecDeque<Step>,
}

impl List {
    /// Another one means that each row may be another track.
    pub const fn edition(&self) -> u32 {
        self.edition
    }

    /// Where the next part starts, if it can be asked for now: until Spotify has confirmed a change,
    /// it may still count from the old order.
    pub fn following(&self) -> Option<u32> {
        self.next.filter(|_| !self.changing)
    }

    /// Whether its tracks can be moved and taken out.
    pub fn can_change(&self) -> bool {
        self.order
            .as_ref()
            .is_some_and(|order| order.version.is_some() && order.places.len() == self.tracks.len())
    }

    /// Puts the track in row `from` in front of the one in row `before`.
    fn rearrange(&mut self, from: usize, before: usize) -> Option<Step> {
        if !self.can_change() {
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
        Some(Step::Move {
            position,
            before: next,
        })
    }

    /// Takes `track` out of every row it is in.
    fn remove(&mut self, track: &MediaUri) -> Option<Step> {
        if !self.can_change() {
            return None;
        }
        let order = self.order.as_mut()?;
        let mut gone = 0;
        let places = std::mem::take(&mut order.places);
        for (place, item) in places.into_iter().zip(std::mem::take(&mut self.tracks)) {
            if item.uri.as_ref() == Some(track) {
                gone += 1;
            } else {
                order.places.push(place - gone);
                self.tracks.push(item);
            }
        }
        (gone > 0).then(|| {
            self.shorten(gone);
            Step::Remove {
                track: track.clone(),
            }
        })
    }

    /// Forgets what is no longer in the library.
    fn forget(&mut self, media: &MediaUri) {
        let before = self.tracks.len() + self.entries.len();
        self.tracks.retain(|item| item.uri.as_ref() != Some(media));
        self.entries.retain(|entry| entry.uri != *media);
        let gone = before - self.tracks.len() - self.entries.len();
        if let Some(gone) = u32::try_from(gone).ok().filter(|gone| *gone > 0) {
            self.shorten(gone);
        }
        self.is_stale |= self.is_loading_all();
    }

    const fn is_loading_all(&self) -> bool {
        self.loading && self.loaded.is_none()
    }

    /// After `gone` rows went away.
    fn shorten(&mut self, gone: u32) {
        self.edition = self.edition.wrapping_add(1);
        self.next = self.next.map(|next| next.saturating_sub(gone));
        // The next part now starts somewhere else.
        self.loading = self.is_loading_all();
    }

    fn next_change(&mut self, playlist: &MediaUri) -> Option<PlaylistChange> {
        let version = self.order.as_ref()?.version.clone()?;
        let step = self.waiting.pop_front()?;
        self.changing = true;
        Some(PlaylistChange {
            playlist: playlist.clone(),
            step,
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

    /// Why the first page is not up to date. The parts of it mostly fail for the same reason.
    pub fn home_trouble(&self, profile: Option<&ProfileId>) -> Option<&str> {
        let mut lists = HOME.iter().filter_map(|shelf| self.get(profile, shelf));
        lists.find_map(|list| list.error.as_deref())
    }

    /// What is known to play from the whole of `shelf`, and where the rest of it starts.
    pub fn known(&self, profile: &ProfileId, shelf: &Shelf) -> (Vec<MediaUri>, Option<u32>) {
        let list = self.get(Some(profile), shelf);
        match list.filter(|list| !list.tracks.is_empty()) {
            Some(list) => (list.from(shelf, 0).0, list.next),
            None => (Vec::new(), Some(0)),
        }
    }

    /// Whether `shelf` has to be loaded now. Notes that it is.
    pub fn open(&mut self, profile: &ProfileId, shelf: &Shelf, now_ms: u64) -> bool {
        let list = self.entry(profile, shelf);
        let is_fresh = list.loaded.is_some_and(|loaded| now_ms < loaded + FRESH_MS);
        if list.loading || list.changing || is_fresh {
            return false;
        }
        list.loading = true;
        list.asked = 0;
        list.loaded = None;
        list.is_stale = false;
        list.error = None;
        true
    }

    /// The offset of the next part, if there is one and nobody loads it yet.
    pub fn more(&mut self, profile: &ProfileId, shelf: &Shelf) -> Option<u32> {
        let list = self.entry(profile, shelf);
        let next = list.following().filter(|_| !list.loading)?;
        list.loading = true;
        list.asked = next;
        list.error = None;
        Some(next)
    }

    /// Returns whether the shelf has to be opened again, because it changed since it was asked for.
    pub fn loaded(
        &mut self,
        profile: &ProfileId,
        shelf: &Shelf,
        offset: u32,
        answer: Result<Answer, String>,
        now_ms: u64,
    ) -> bool {
        let list = self.0.get_mut(&(profile.clone(), shelf.clone()));
        // Otherwise it was forgotten or changed on the way.
        let Some(list) = list.filter(|list| list.loading && list.asked == offset) else {
            return false;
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
            Ok(Answer::Entries(mut page)) => {
                // Searches repeat themselves.
                let known = if offset == 0 { &[][..] } else { &list.entries };
                let mut seen: HashSet<_> = known.iter().map(|entry| entry.uri.clone()).collect();
                page.items.retain(|entry| seen.insert(entry.uri.clone()));
                list.next = put(&mut list.entries, offset, page);
            }
            Ok(_) => {}
            Err(error) => {
                list.error = Some(error);
                return false;
            }
        }
        if offset == 0 && !list.is_stale {
            list.loaded = Some(now_ms);
        }
        std::mem::take(&mut list.is_stale)
    }

    /// Puts the track in row `from` of a playlist in front of the one in row `before`. Shows it at
    /// once, and returns what to ask Spotify for, unless another change has to be confirmed first.
    /// The answer goes to [`changed`](Self::changed).
    pub fn rearrange(
        &mut self,
        profile: &ProfileId,
        shelf: &Shelf,
        from: usize,
        before: usize,
    ) -> Option<PlaylistChange> {
        self.change(profile, shelf, |list| list.rearrange(from, before))
    }

    /// Takes `track` out of a playlist, wherever it is in there. Otherwise like
    /// [`rearrange`](Self::rearrange).
    pub fn remove(
        &mut self,
        profile: &ProfileId,
        shelf: &Shelf,
        track: &MediaUri,
    ) -> Option<PlaylistChange> {
        self.change(profile, shelf, |list| list.remove(track))
    }

    fn change(
        &mut self,
        profile: &ProfileId,
        shelf: &Shelf,
        change: impl FnOnce(&mut List) -> Option<Step>,
    ) -> Option<PlaylistChange> {
        let Shelf::Tracks(playlist) = shelf else {
            return None;
        };
        let list = self.0.get_mut(&(profile.clone(), shelf.clone()))?;
        let step = change(list)?;
        list.waiting.push_back(step);
        if list.loaded.is_none() {
            // It is being loaded again, and would come back as it was.
            list.loading = false;
        }
        if list.changing {
            return None;
        }
        list.next_change(playlist)
    }

    /// Notes the version Spotify gave the changed playlist, and returns what to ask for next. After
    /// an error the list has to be opened again: what it shows is wrong.
    pub fn changed(
        &mut self,
        profile: &ProfileId,
        shelf: &Shelf,
        version: Option<String>,
    ) -> Option<PlaylistChange> {
        let Shelf::Tracks(playlist) = shelf else {
            return None;
        };
        let list = self.0.get_mut(&(profile.clone(), shelf.clone()));
        let list = list.filter(|list| list.changing)?;
        list.changing = false;
        if version.is_none() {
            list.waiting.clear();
            list.loaded = None;
            // The next part would be added to the wrong tracks.
            list.loading = false;
        }
        list.order.as_mut()?.version = version;
        list.next_change(playlist)
    }

    /// After `media` was added to the library or removed from it. What is shown has to be opened
    /// again.
    pub fn saved(&mut self, profile: &ProfileId, media: &MediaUri, saved: bool) {
        let shelf = match media.kind() {
            MediaKind::Track => Shelf::Liked,
            MediaKind::Album => Shelf::Albums,
            MediaKind::Playlist => Shelf::Playlists,
            MediaKind::Artist => Shelf::Artists,
            _ => return,
        };
        if saved {
            self.outdated(profile, &shelf);
        } else {
            self.entry(profile, &shelf).forget(media);
        }
    }

    /// After playlists were changed. What is shown has to be opened again.
    pub fn edited(&mut self, profile: &ProfileId, edit: &Edit) {
        match edit {
            Edit::Create { .. } => self.outdated(profile, &Shelf::Playlists),
            Edit::Rename { playlist, name } => {
                let list = self.entry(profile, &Shelf::Playlists);
                for entry in &mut list.entries {
                    if entry.uri == *playlist {
                        name.as_str().clone_into(&mut entry.title);
                    }
                }
                // An answer that is on its way still has the old name.
                list.is_stale |= list.is_loading_all();
            }
            Edit::Add { playlist, .. } => {
                self.outdated(profile, &Shelf::Tracks(playlist.clone()));
            }
        }
    }

    fn outdated(&mut self, profile: &ProfileId, shelf: &Shelf) {
        let list = self.entry(profile, shelf);
        if list.is_loading_all() {
            list.is_stale = true;
        } else {
            list.loaded = None;
            // A later part does not fit to what will be loaded.
            list.loading = false;
        }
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
        shelves.saved(&sam, &song(1), true);
        assert!(shelves.open(&sam, &shelf, 0));
        shelves.loaded(&sam, &shelf, 0, Err("no".into()), 0);
        let list = shelves.get(Some(&sam), &shelf).unwrap();
        assert_eq!(list.tracks.len(), 3, "an error hides nothing");
        assert!(shelves.open(&sam, &shelf, 0));
        assert!(shelves.get(None, &shelf).is_none());
    }

    #[test]
    fn a_search_that_repeats_itself_shows_everything_once() {
        let sam: ProfileId = "sam".parse().unwrap();
        let mut shelves = Shelves::default();
        let shelf = Shelf::Mood(Mood::Chill);
        let part = |numbers: &[u32], next| {
            let entry = |number: &u32| Entry {
                uri: format!("spotify:playlist:{number:022}").parse().unwrap(),
                title: number.to_string(),
                subtitle: String::new(),
                art_url: None,
                can_change: false,
                is_own: None,
            };
            Answer::Entries(Page {
                items: numbers.iter().map(entry).collect(),
                next,
                order: None,
            })
        };
        for _ in 0..2 {
            shelves.open(&sam, &shelf, 0);
            shelves.loaded(&sam, &shelf, 0, Ok(part(&[1, 2], Some(10))), 0);
            assert_eq!(shelves.more(&sam, &shelf), Some(10));
            shelves.loaded(&sam, &shelf, 10, Ok(part(&[2, 3, 3], None)), 0);
            let list = shelves.get(Some(&sam), &shelf).unwrap();
            let titles: Vec<_> = list.entries.iter().map(|entry| &*entry.title).collect();
            assert_eq!(titles, ["1", "2", "3"]);
            assert!(!shelves.open(&sam, &shelf, FRESH_MS - 1));
            shelves.outdated(&sam, &shelf);
        }
    }

    #[test]
    fn a_shelf_plays_before_it_was_opened() {
        let sam: ProfileId = "sam".parse().unwrap();
        let mut shelves = Shelves::default();
        let station = Shelf::Station(song(1));
        assert_eq!(shelves.known(&sam, &station), (Vec::new(), Some(0)));
        shelves.open(&sam, &station, 0);
        assert_eq!(shelves.known(&sam, &station), (Vec::new(), Some(0)));
        shelves.loaded(&sam, &station, 0, Ok(page(1, Some(1))), 0);
        assert_eq!(shelves.known(&sam, &station).1, Some(1));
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
    fn the_first_page_keeps_what_it_had_and_fails_once() {
        let sam: ProfileId = "sam".parse().unwrap();
        let mut shelves = Shelves::default();
        for shelf in HOME {
            shelves.open(&sam, &shelf, 0);
            shelves.loaded(&sam, &shelf, 0, Ok(page(2, None)), 0);
        }
        assert_eq!(shelves.home_trouble(Some(&sam)), None);
        for shelf in &HOME[1..] {
            assert!(shelves.open(&sam, shelf, FRESH_MS));
            let answer = Err("back in 43 min".into());
            shelves.loaded(&sam, shelf, 0, answer, FRESH_MS);
        }
        assert_eq!(shelves.home_trouble(Some(&sam)), Some("back in 43 min"));
        assert_eq!(shelves.home_trouble(None), None);
        let lists = HOME.map(|shelf| shelves.get(Some(&sam), &shelf).unwrap().tracks.len());
        assert_eq!(lists, [2; 4]);
        assert!(
            shelves.open(&sam, &HOME[1], FRESH_MS),
            "it can be tried again"
        );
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

    const fn step_to((position, before): (u32, u32)) -> Step {
        Step::Move { position, before }
    }

    fn song(number: u32) -> MediaUri {
        format!("spotify:track:{number:022}").parse().unwrap()
    }

    #[test]
    fn a_song_leaves_a_playlist_from_all_its_places() {
        let (sam, shelf, mut shelves) = mix();
        assert!(shelves.open(&sam, &shelf, FRESH_MS));
        let Answer::Tracks(mut page) = part("abab", &[0, 2, 3, 4], Some("v1"), Some(100)) else {
            unreachable!()
        };
        for (item, number) in page.items.iter_mut().zip([1, 2, 1, 2]) {
            item.uri = Some(song(number));
        }
        shelves.loaded(&sam, &shelf, 0, Ok(Answer::Tracks(page)), FRESH_MS);
        assert_eq!(shelves.more(&sam, &shelf), Some(100));
        let change = shelves.remove(&sam, &shelf, &song(1)).unwrap();
        assert_eq!(change.step, Step::Remove { track: song(1) });
        assert_eq!(titles(&shelves, &sam, &shelf), "bb");
        let late = part("x", &[100], None, None);
        shelves.loaded(&sam, &shelf, 100, Ok(late), FRESH_MS);
        assert_eq!(titles(&shelves, &sam, &shelf), "bb");
        assert_eq!(shelves.more(&sam, &shelf), None, "not in between");
        assert_eq!(shelves.rearrange(&sam, &shelf, 1, 0), None, "it waits");
        let next = shelves.changed(&sam, &shelf, Some("v2".into())).unwrap();
        assert_eq!((next.step, &*next.version), (step_to((2, 1)), "v2"));
        shelves.changed(&sam, &shelf, Some("v3".into()));
        assert_eq!(shelves.more(&sam, &shelf), Some(98));
        assert_eq!(shelves.remove(&sam, &shelf, &song(1)), None);
    }

    #[test]
    fn what_was_changed_is_loaded_again() {
        let (sam, shelf, mut shelves) = mix();
        let Shelf::Tracks(playlist) = shelf.clone() else {
            unreachable!()
        };
        let add = Edit::Add {
            playlist: playlist.clone(),
            media: vec![song(1)].try_into().unwrap(),
        };
        shelves.edited(&sam, &add);
        assert!(shelves.open(&sam, &shelf, 0));
        shelves.edited(&sam, &add);
        assert!(!shelves.open(&sam, &shelf, 0), "already on its way");
        let old = part("abc", &[0, 1, 2], Some("v1"), None);
        assert!(shelves.loaded(&sam, &shelf, 0, Ok(old), 0));
        assert_eq!(titles(&shelves, &sam, &shelf), "abc", "better than nothing");
        assert!(shelves.open(&sam, &shelf, 0));
        let new = part("abcd", &[0, 1, 2, 3], Some("v2"), None);
        assert!(!shelves.loaded(&sam, &shelf, 0, Ok(new), 0));
        assert!(!shelves.open(&sam, &shelf, 0));
        assert!(shelves.open(&sam, &Shelf::Playlists, 0));
        shelves.saved(&sam, &playlist, false);
        let playlists = Answer::Entries(Page {
            items: Vec::new(),
            next: None,
            order: None,
        });
        assert!(shelves.loaded(&sam, &Shelf::Playlists, 0, Ok(playlists), 0));
    }

    #[test]
    fn what_leaves_the_library_leaves_its_list() {
        let sam: ProfileId = "sam".parse().unwrap();
        let mut shelves = Shelves::default();
        let Answer::Tracks(mut liked) = page(3, Some(50)) else {
            unreachable!()
        };
        liked.items[1].uri = Some(song(1));
        assert!(shelves.open(&sam, &Shelf::Liked, 0));
        shelves.loaded(&sam, &Shelf::Liked, 0, Ok(Answer::Tracks(liked)), 0);
        shelves.saved(&sam, &song(1), false);
        shelves.saved(&sam, &song(2), false);
        let list = shelves.get(Some(&sam), &Shelf::Liked).unwrap();
        assert_eq!((list.tracks.len(), list.next), (2, Some(49)));
        assert!(!shelves.open(&sam, &Shelf::Liked, 0), "still fresh");
    }

    #[test]
    fn who_is_followed_is_loaded_again_and_who_is_not_leaves() {
        let (sam, mut shelves) = ("sam".parse().unwrap(), Shelves::default());
        let artist = |number| Entry {
            uri: format!("spotify:artist:{number:022}").parse().unwrap(),
            title: "Mira".into(),
            subtitle: String::new(),
            art_url: None,
            can_change: false,
            is_own: None,
        };
        let page = Page {
            items: vec![artist(1), artist(2)],
            next: None,
            order: None,
        };
        assert!(shelves.open(&sam, &Shelf::Artists, 0));
        shelves.loaded(&sam, &Shelf::Artists, 0, Ok(Answer::Entries(page)), 0);
        shelves.saved(&sam, &artist(1).uri, false);
        let list = shelves.get(Some(&sam), &Shelf::Artists).unwrap();
        assert_eq!(list.entries, [artist(2)]);
        assert!(!shelves.open(&sam, &Shelf::Artists, 1));
        shelves.saved(&sam, &artist(3).uri, true);
        assert!(shelves.open(&sam, &Shelf::Artists, 1));
    }

    #[test]
    fn a_renamed_playlist_keeps_its_place() {
        let sam: ProfileId = "sam".parse().unwrap();
        let mut shelves = Shelves::default();
        let playlist: MediaUri = "spotify:playlist:4uLU6hMCjMI75M1A2tKUQC".parse().unwrap();
        let entry = Entry {
            uri: playlist.clone(),
            title: "Rain".into(),
            subtitle: String::new(),
            art_url: None,
            can_change: true,
            is_own: Some(true),
        };
        let page = Page {
            items: vec![entry],
            next: None,
            order: None,
        };
        assert!(shelves.open(&sam, &Shelf::Playlists, 0));
        let answer = || Ok(Answer::Entries(page.clone()));
        shelves.loaded(&sam, &Shelf::Playlists, 0, answer(), 0);
        let name = "Snow".parse().unwrap();
        let rename = Edit::Rename { playlist, name };
        shelves.edited(&sam, &rename);
        let list = shelves.get(Some(&sam), &Shelf::Playlists).unwrap();
        assert_eq!(list.entries[0].title, "Snow");
        assert!(shelves.open(&sam, &Shelf::Playlists, FRESH_MS));
        shelves.edited(&sam, &rename);
        let has_old_name = shelves.loaded(&sam, &Shelf::Playlists, 0, answer(), FRESH_MS);
        assert!(has_old_name, "it is asked for again");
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
            assert_eq!(change.step, step_to(asked), "{shown}");
            assert_eq!(change.version, format!("v{}", step + 1));
            assert_eq!(titles(&shelves, &sam, &shelf), shown);
            let version = Some(format!("v{}", step + 2));
            shelves.changed(&sam, &shelf, version);
        }
    }

    #[test]
    fn a_playlist_can_be_rearranged_across_its_parts() {
        let (sam, shelf, mut shelves) = mix();
        assert_eq!(shelves.more(&sam, &shelf), Some(5));
        // Dropped while the next part is on its way.
        shelves.rearrange(&sam, &shelf, 0, 1);
        shelves.rearrange(&sam, &shelf, 0, 2).unwrap();
        shelves.changed(&sam, &shelf, Some("v2".into()));
        shelves.loaded(&sam, &shelf, 5, Ok(part("de", &[5, 7], None, None)), 0);
        assert_eq!(titles(&shelves, &sam, &shelf), "bacde");
        let change = shelves.rearrange(&sam, &shelf, 0, 5).unwrap();
        assert_eq!((change.step, &*change.version), (step_to((1, 8)), "v2"));
    }

    #[test]
    fn one_change_follows_the_other() {
        let (sam, shelf, mut shelves) = mix();
        shelves.rearrange(&sam, &shelf, 2, 0).unwrap();
        assert_eq!(shelves.rearrange(&sam, &shelf, 0, 3), None, "it waits");
        assert_eq!(titles(&shelves, &sam, &shelf), "abc", "but is shown");
        assert!(!shelves.open(&sam, &shelf, 10 * FRESH_MS), "not in between");
        let next = shelves.changed(&sam, &shelf, Some("v2".into())).unwrap();
        assert_eq!((next.step, &*next.version), (step_to((0, 4)), "v2"));
        assert_eq!(shelves.changed(&sam, &shelf, Some("v3".into())), None);
        let next = shelves.rearrange(&sam, &shelf, 1, 0).unwrap();
        assert_eq!(next.version, "v3");
    }

    #[test]
    fn after_a_mistake_spotify_knows_the_order() {
        let (sam, shelf, mut shelves) = mix();
        assert_eq!(shelves.more(&sam, &shelf), Some(5));
        shelves.rearrange(&sam, &shelf, 2, 0).unwrap();
        shelves.rearrange(&sam, &shelf, 2, 0);
        assert_eq!(shelves.changed(&sam, &shelf, None), None);
        assert!(!shelves.get(Some(&sam), &shelf).unwrap().can_change());
        assert!(shelves.open(&sam, &shelf, 0));
        let late = part("de", &[5, 7], None, None);
        shelves.loaded(&sam, &shelf, 5, Ok(late), 0);
        let again = part("abc", &[0, 1, 2], Some("v1"), None);
        shelves.loaded(&sam, &shelf, 0, Ok(again), 0);
        assert_eq!(titles(&shelves, &sam, &shelf), "abc");
        assert!(shelves.get(Some(&sam), &shelf).unwrap().can_change());
    }

    #[test]
    fn an_old_answer_does_not_undo_a_change() {
        let (sam, shelf, mut shelves) = mix();
        assert!(shelves.open(&sam, &shelf, FRESH_MS));
        shelves.rearrange(&sam, &shelf, 2, 0).unwrap();
        let old = part("abc", &[0, 2, 4], Some("v1"), Some(5));
        shelves.loaded(&sam, &shelf, 0, Ok(old.clone()), FRESH_MS);
        assert_eq!(titles(&shelves, &sam, &shelf), "cab");
        shelves.changed(&sam, &shelf, Some("v2".into()));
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
        shelves.changed(&sam, &shelf, Some("v2".into()));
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
