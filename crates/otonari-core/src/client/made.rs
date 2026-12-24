//! Pages that Otonari puts together: Spotify keeps its mixes, stations and moods away from apps.

use super::{List, Shelf};
use crate::{Edit, Item, MediaKind, MediaList, MediaUri, Mood, Period, PlaylistName};

/// In the order to show them.
pub const PERIODS: [Period; 3] = [Period::Weeks, Period::Months, Period::Year];
pub const MOODS: [Mood; 10] = [
    Mood::Chill,
    Mood::Focus,
    Mood::Happy,
    Mood::Party,
    Mood::Workout,
    Mood::Dinner,
    Mood::Calm,
    Mood::Sleep,
    Mood::Sad,
    Mood::RoadTrip,
];

impl Mood {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Chill => "Chill",
            Self::Focus => "Focus",
            Self::Happy => "Happy",
            Self::Party => "Party",
            Self::Workout => "Workout",
            Self::Dinner => "Dinner",
            Self::Calm => "Calm",
            Self::Sleep => "Sleep",
            Self::Sad => "Sad",
            Self::RoadTrip => "Road trip",
        }
    }
}

const STATIONS: usize = 6;

/// How a page looks that is no album, playlist or artist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Made {
    pub shelf: Shelf,
    pub kind: &'static str,
    pub title: String,
    pub subtitle: String,
    pub art_url: Option<String>,
}

impl Made {
    /// `list` is what is known of its songs.
    pub fn mix(period: Period, list: Option<&List>) -> Self {
        // The same song is often in front of all three.
        let (title, place) = match period {
            Period::Weeks => ("Past four weeks", 0),
            Period::Months => ("Past six months", 1),
            Period::Year => ("Past year", 2),
        };
        Self {
            shelf: Shelf::Mix(period),
            kind: "Top mix",
            title: title.into(),
            subtitle: "What you played most".into(),
            art_url: list.and_then(|list| cover(list, place)),
        }
    }

    pub fn mood(mood: Mood) -> Self {
        Self {
            shelf: Shelf::Mood(mood),
            kind: "Mood",
            title: mood.name().into(),
            subtitle: "Playlists by Spotify and by other people".into(),
            art_url: None,
        }
    }

    /// Songs that go with `of`, a song or an artist.
    pub fn station(of: MediaUri, title: String, subtitle: String, art_url: Option<String>) -> Self {
        Self {
            shelf: Shelf::Station(of),
            kind: "Station, from the playlists of other people",
            title,
            subtitle,
            art_url,
        }
    }

    /// Stations for the first songs of `list`, each by somebody else.
    pub fn stations(list: &List) -> Vec<Self> {
        let mut songs: Vec<&Item> = Vec::new();
        for item in list.tracks.iter().filter(|item| has_station(item)) {
            let is_new = songs.iter().all(|song| lead(song) != lead(item));
            if is_new && songs.len() < STATIONS {
                songs.push(item);
            }
        }
        let station = |item: &Item| {
            let (title, artist) = (item.title.clone(), item.artist.clone());
            Some(Self::station(
                item.uri.clone()?,
                title,
                artist,
                item.art_url.clone(),
            ))
        };
        songs.into_iter().filter_map(station).collect()
    }

    /// Makes a playlist with the songs of `list`. `None` while there are none, or no name.
    pub fn keep(&self, list: &List) -> Option<Edit> {
        if self.title.is_empty() {
            return None;
        }
        let (media, _) = list.from(&self.shelf, 0);
        let kind = match self.shelf {
            Shelf::Station(_) => "Station",
            _ => self.kind,
        };
        Some(Edit::Create {
            name: PlaylistName::from_title(&format!("{kind}: {}", self.title))?,
            media: MediaList::try_from(media).ok()?,
        })
    }
}

/// The artist who is named first.
fn lead(item: &Item) -> &str {
    item.artist.split(", ").next().unwrap_or_default()
}

fn has_station(item: &Item) -> bool {
    let kind = item.uri.as_ref().map(MediaUri::kind);
    kind == Some(MediaKind::Track)
}

/// The cover at `place` among the different ones of `list`, or the last one.
fn cover(list: &List, place: usize) -> Option<String> {
    let mut covers: Vec<&String> = Vec::new();
    for url in list.tracks.iter().filter_map(|item| item.art_url.as_ref()) {
        if covers.len() > place {
            break;
        }
        if !covers.contains(&url) {
            covers.push(url);
        }
    }
    covers.last().copied().cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Item;

    #[allow(clippy::field_reassign_with_default)] // the others are private
    fn list(covers: &str) -> List {
        let item = |cover: char| Item {
            uri: "spotify:track:4uLU6hMCjMI75M1A2tKUQC".parse().ok(),
            title: "Rain".into(),
            artist: String::new(),
            album: String::new(),
            art_url: Some(cover.into()),
            duration_ms: None,
        };
        let mut list = List::default();
        list.tracks = covers.chars().map(item).collect();
        list
    }

    #[test]
    fn mixes_of_the_same_songs_have_different_covers() {
        let covers = |list: &List| {
            PERIODS.map(|period| Made::mix(period, Some(list)).art_url.unwrap_or_default())
        };
        assert_eq!(covers(&list("aabbcd")), ["a", "b", "c"]);
        assert_eq!(covers(&list("ab")), ["a", "b", "b"]);
        assert_eq!(covers(&list("")), ["", "", ""]);
        assert_eq!(Made::mix(Period::Year, None).art_url, None);
    }

    #[test]
    fn stations_start_from_songs_by_different_people() {
        let mut list = list("abcdefghi");
        for (item, artist) in list.tracks.iter_mut().zip("aabcdefgh".chars()) {
            item.artist = artist.into();
        }
        list.tracks[1].artist = "a, z".into();
        let stations = Made::stations(&list);
        let artists: String = stations.iter().map(|made| &*made.subtitle).collect();
        assert_eq!(artists, "abcdef");
        assert_eq!(stations[1].art_url.as_deref(), Some("c"));
        let Some(Edit::Create { name, .. }) = stations[0].keep(&list) else {
            panic!("it has songs");
        };
        assert_eq!(name.as_str(), "Station: Rain");
        let unknown = Made {
            title: String::new(),
            ..stations[0].clone()
        };
        assert_eq!(unknown.keep(&list), None);
    }

    #[test]
    fn a_mix_is_kept_under_its_name() {
        let mix = Made::mix(Period::Year, None);
        assert_eq!(mix.keep(&list("")), None);
        let Some(Edit::Create { name, media }) = mix.keep(&list("ab")) else {
            panic!("it has songs");
        };
        assert_eq!(name.as_str(), "Top mix: Past year");
        assert_eq!(media.as_slice().len(), 2);
    }
}
