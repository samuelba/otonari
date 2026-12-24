//! Songs that go with a song or an artist. Spotify does not tell apps what it recommends, so these
//! come from what people have put together in their playlists.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use otonari_core::{Entry, Item, MediaKind, MediaUri};
use tokio::sync::OnceCell;
use tokio::task::JoinSet;
use tokio::time::Instant;

use crate::client::Call;
use crate::library::PLAYLIST_LIMIT;
use crate::wire::{Named, Row, Track};
use crate::{Spotify, SpotifyError};

/// How many playlists are read. Each one is a request.
const SOURCES: usize = 6;
const LONGEST: usize = 50;
const MOST_BY_ONE: usize = 3;
/// What is in playlists changes slowly.
const KEPT: Duration = Duration::from_secs(12 * 60 * 60);
const MOST_KEPT: usize = 100;
/// What stands behind the name of a song when it is another recording of it, or has guests.
const VERSIONS: [&str; 17] = [
    "acoustic",
    "cover",
    "demo",
    "edit",
    "feat",
    "ft",
    "instrumental",
    "karaoke",
    "live",
    "mix",
    "mono",
    "piano",
    "remaster",
    "remastered",
    "remix",
    "stereo",
    "version",
];

type Made = Arc<OnceCell<Vec<Item>>>;

/// Stations that were made already: one takes many requests.
#[derive(Debug, Default)]
pub struct Stations(Mutex<HashMap<MediaUri, (Instant, Made)>>);

impl Stations {
    /// Whoever asks for the same one meanwhile waits for it.
    fn of(&self, of: &MediaUri) -> Made {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.retain(|_, (since, _)| since.elapsed() < KEPT);
        if all.len() >= MOST_KEPT && !all.contains_key(of) {
            let oldest = all.iter().min_by_key(|(_, (since, _))| *since);
            if let Some(oldest) = oldest.map(|(of, _)| of.clone()) {
                all.remove(&oldest);
            }
        }
        let (_, made) = all
            .entry(of.clone())
            .or_insert_with(|| (Instant::now(), Made::default()));
        made.clone()
    }
}

#[derive(Debug, Clone)]
struct Song {
    /// The first one, because others are only named on some albums.
    artist: String,
    item: Item,
}

impl Song {
    fn new(track: Track) -> Self {
        let artist = track.artist().to_owned();
        let item = track.item();
        Self { artist, item }
    }

    /// The same song has another URI on every album.
    fn key(&self) -> Key {
        Key {
            title: plain(&self.item.title).to_lowercase(),
            artist: self.artist.to_lowercase(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Key {
    title: String,
    artist: String,
}

struct Seed {
    /// `None` for an artist.
    song: Option<Song>,
    searches: [String; 2],
}

struct Found {
    item: Item,
    /// In how many playlists it is.
    count: usize,
    /// How far in front it is in the first of them.
    place: usize,
}

impl Spotify {
    pub async fn station(&self, of: &MediaUri) -> Result<Vec<Item>, SpotifyError> {
        let made = self.stations().of(of);
        let songs = made.get_or_try_init(|| self.make_station(of)).await?;
        Ok(songs.clone())
    }

    async fn make_station(&self, of: &MediaUri) -> Result<Vec<Item>, SpotifyError> {
        let seed = self.seed(of).await?;
        let [first, second] = &seed.searches;
        let (first, second) = tokio::try_join!(
            self.playlists_about(first, 0),
            self.playlists_about(second, 0)
        )?;
        let playlists = self.songs_in(sources(first.items, second.items)).await?;
        let songs = blend(seed.song, playlists);
        if songs.len() > 1 {
            Ok(songs)
        } else {
            Err(SpotifyError::NoStation)
        }
    }

    async fn seed(&self, of: &MediaUri) -> Result<Seed, SpotifyError> {
        let id = of.id();
        let (song, artist) = match of.kind() {
            MediaKind::Track => {
                let song = Song::new(self.fetch(Call::get(format!("/tracks/{id}"))).await?);
                let artist = song.artist.clone();
                (Some(song), artist)
            }
            MediaKind::Artist => {
                let Named { name } = self.fetch(Call::get(format!("/artists/{id}"))).await?;
                (None, name)
            }
            kind => return Err(SpotifyError::Unsupported(kind)),
        };
        if artist.is_empty() {
            return Err(SpotifyError::NoStation);
        }
        let radio = format!("{artist} radio");
        let searches = match &song {
            Some(song) => {
                let title = plain(&song.item.title);
                [format!("songs like {title} {artist}"), radio]
            }
            None => [radio, format!("songs like {artist}")],
        };
        Ok(Seed { song, searches })
    }

    /// The first songs of each playlist, without the playlists that Spotify hides.
    async fn songs_in(&self, playlists: Vec<MediaUri>) -> Result<Vec<Vec<Song>>, SpotifyError> {
        let mut asked = JoinSet::new();
        for (place, playlist) in playlists.into_iter().enumerate() {
            let spotify = self.clone();
            asked.spawn(async move { (place, spotify.first_songs(&playlist).await) });
        }
        let mut answers = asked.join_all().await;
        answers.sort_by_key(|(place, _)| *place);
        let answers = answers.into_iter().map(|(_, songs)| songs);
        let is_hidden = |songs: &Result<_, _>| matches!(songs, Err(SpotifyError::Refused { .. }));
        answers.filter(|songs| !is_hidden(songs)).collect()
    }

    async fn first_songs(&self, playlist: &MediaUri) -> Result<Vec<Song>, SpotifyError> {
        let path = format!("/playlists/{}/items", playlist.id());
        let songs = self.list(&path, PLAYLIST_LIMIT, 0).await?;
        let song = |row: Row| Some(Song::new(row.content()?)).filter(is_song);
        Ok(songs.page(song).items)
    }
}

/// Playlists may also have episodes, and files that only their owner has.
fn is_song(song: &Song) -> bool {
    let kind = song.item.uri.as_ref().map(MediaUri::kind);
    kind == Some(MediaKind::Track)
}

/// Takes turns between both searches. What is in Spotify's own playlists is hidden.
fn sources(first: Vec<Entry>, second: Vec<Entry>) -> Vec<MediaUri> {
    let ranked = |entries: Vec<Entry>, turn: usize| {
        let entries = entries.into_iter().enumerate();
        entries.map(move |(place, entry)| (2 * place + turn, entry))
    };
    let mut entries: Vec<_> = ranked(first, 0).chain(ranked(second, 1)).collect();
    entries.sort_by_key(|(rank, _)| *rank);
    let mut seen = HashSet::new();
    let entries = entries.into_iter().map(|(_, entry)| entry);
    entries
        .filter(|entry| entry.subtitle != "Spotify" && seen.insert(entry.uri.clone()))
        .map(|entry| entry.uri)
        .take(SOURCES)
        .collect()
}

/// Without `- Remastered 2011` or `(feat. Somebody)`, but with `- II. Andante`.
fn plain(title: &str) -> String {
    let is_last = |part: &str| part.starts_with(" - ") && is_version(part);
    let mut parts = parts(title).into_iter();
    let name = parts.next().unwrap_or_default();
    let more = parts.take_while(|part| !is_last(part));
    let more = more.filter(|part| !is_version(part));
    [name].into_iter().chain(more).collect()
}

/// Cuts `title` before each ` - ` and each bracket, but not within brackets.
fn parts(title: &str) -> Vec<&str> {
    let (mut parts, mut start, mut depth) = (Vec::new(), 0, 0_usize);
    for (place, letter) in title.char_indices() {
        let rest = &title[place..];
        if depth == 0
            && [" - ", " (", " ["]
                .iter()
                .any(|sign| rest.starts_with(sign))
        {
            parts.push(&title[start..place]);
            start = place;
        }
        match letter {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    parts.push(&title[start..]);
    parts
}

fn is_version(part: &str) -> bool {
    let part = part.to_lowercase();
    let mut words = part.split(|letter: char| !letter.is_alphanumeric());
    words.any(|word| VERSIONS.contains(&word))
}

/// `song` and then what is in most of the `playlists`, without too much by the same artist.
fn blend(song: Option<Song>, playlists: Vec<Vec<Song>>) -> Vec<Item> {
    let seed = song.as_ref().map(Song::key);
    let mut found: HashMap<Key, Found> = HashMap::new();
    for songs in playlists {
        let mut seen = HashSet::new();
        for (place, song) in songs.into_iter().enumerate() {
            let key = song.key();
            // Others with the same title are covers.
            let is_same = seed.as_ref().is_some_and(|seed| seed.title == key.title);
            if key.title.is_empty() || is_same || !seen.insert(key.clone()) {
                continue;
            }
            let first = Found {
                item: song.item,
                count: 0,
                place,
            };
            found.entry(key).or_insert(first).count += 1;
        }
    }
    let mut found: Vec<_> = found.into_iter().collect();
    // The key makes the order the same every time.
    found.sort_by_cached_key(|(key, found)| (Reverse(found.count), found.place, key.clone()));
    let mut by_artist: HashMap<String, usize> = HashMap::new();
    by_artist.extend(seed.map(|seed| (seed.artist, 1)));
    let songs = found.into_iter().filter_map(|(key, found)| {
        let count = by_artist.entry(key.artist).or_default();
        *count += 1;
        (*count <= MOST_BY_ONE).then_some(found.item)
    });
    let first = song.map(|song| song.item);
    first.into_iter().chain(songs).take(LONGEST).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(title: &str, artist: &str) -> Song {
        Song {
            artist: artist.into(),
            item: Item {
                uri: None,
                title: title.into(),
                artist: artist.into(),
                album: String::new(),
                art_url: None,
                duration_ms: None,
            },
        }
    }

    fn titles(items: &[Item]) -> Vec<&str> {
        items.iter().map(|item| &*item.title).collect()
    }

    #[test]
    fn songs_in_several_playlists_come_first() {
        let playlists = vec![
            vec![song("Once", "A"), song("Twice", "B")],
            vec![song("", "C"), song("Twice - Live", "B"), song("Twice", "B")],
        ];
        let songs = blend(Some(song("Rain", "Z")), playlists);
        assert_eq!(titles(&songs), ["Rain", "Twice", "Once"]);
    }

    #[test]
    fn a_station_has_the_same_order_every_time() {
        let by = |artist: &str| vec![song("Home", artist)];
        for _ in 0..20 {
            let songs = blend(None, vec![by("C"), by("A"), by("D"), by("B")]);
            let artists: Vec<_> = songs.iter().map(|item| &*item.artist).collect();
            assert_eq!(artists, ["A", "B", "C", "D"]);
        }
    }

    #[test]
    fn a_station_has_no_covers_of_its_song() {
        let playlist = vec![song("Rain (Piano Version)", "A"), song("Rainbow", "B")];
        let songs = blend(Some(song("Rain - Remastered", "Z")), vec![playlist]);
        assert_eq!(titles(&songs), ["Rain - Remastered", "Rainbow"]);
    }

    #[test]
    fn nobody_fills_a_station_alone() {
        let playlist: Vec<_> = (0..60)
            .map(|number| song(&number.to_string(), if number < 9 { "A" } else { "B" }))
            .collect();
        let songs = blend(None, vec![playlist.clone()]);
        assert_eq!(titles(&songs), ["0", "1", "2", "9", "10", "11"]);
        let songs = blend(Some(song("Rain", "A")), vec![playlist]);
        assert_eq!(titles(&songs), ["Rain", "0", "1", "9", "10", "11"]);
    }

    #[test]
    fn a_title_loses_only_what_is_not_its_name() {
        assert_eq!(plain("Rain - Remastered 2011"), "Rain");
        assert_eq!(plain("Rain (feat. Sun) [Live]"), "Rain");
        assert_eq!(plain("Rain - 2011 Mix"), "Rain");
        assert_eq!(plain("Rain (Live at Wembley - 1986)"), "Rain");
        assert_eq!(plain("Rain - Live - At Wembley"), "Rain");
        assert_eq!(plain("Rain (feat. Sun [Moon])"), "Rain");
        assert_eq!(plain("No. 5 - II. Andante - Live"), "No. 5 - II. Andante");
        assert_eq!(plain("Rain (Part 2) - Remastered"), "Rain (Part 2)");
        for title in ["(No) Rain", "Alive (With You)", "雨 - 夜", ""] {
            assert_eq!(plain(title), title);
        }
    }

    #[test]
    fn a_full_store_forgets_only_the_oldest_station() {
        let of =
            |number: usize| -> MediaUri { format!("spotify:track:{number:022}").parse().unwrap() };
        let stations = Stations::default();
        let all: Vec<_> = (0..MOST_KEPT).map(|n| stations.of(&of(n))).collect();
        assert!(Arc::ptr_eq(&stations.of(&of(0)), &all[0]));
        stations.of(&of(MOST_KEPT));
        assert!(Arc::ptr_eq(&stations.of(&of(1)), &all[1]));
        assert!(!Arc::ptr_eq(&stations.of(&of(0)), &all[0]));
    }
}
