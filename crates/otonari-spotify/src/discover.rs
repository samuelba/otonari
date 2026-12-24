//! Playlists for a mood. Spotify does not tell apps which ones it recommends, so some of its own are
//! named here, and a search finds the others.

use otonari_core::{Entry, MediaUri, Mood, Page};
use tokio::task::JoinSet;

use crate::client::Call;
use crate::library::{Found, SEARCH_LIMIT};
use crate::wire::Collection;
use crate::{Spotify, SpotifyError};

/// Spotify refuses to search further.
const SEARCH_END: u32 = 1000;

/// What to search for, and the IDs of playlists that Spotify has kept for years.
const fn sources(mood: Mood) -> (&'static str, &'static [&'static str]) {
    match mood {
        // Chill Hits, Chill Tracks, Chillout Lounge
        Mood::Chill => (
            "chill",
            &[
                "37i9dQZF1DX4WYpdgoIcn6",
                "37i9dQZF1DX6VdMW310YC7",
                "37i9dQZF1DWTvNyxOwkztu",
            ],
        ),
        // Deep Focus, lofi beats, Intense Studying
        Mood::Focus => (
            "focus",
            &[
                "37i9dQZF1DWZeKCadgRdKQ",
                "37i9dQZF1DWWQRwui0ExPn",
                "37i9dQZF1DX8NTLI2TtZa6",
            ],
        ),
        // Happy Hits!, Mood Booster, Have a Great Day!
        Mood::Happy => (
            "happy",
            &[
                "37i9dQZF1DXdPec7aLTmlC",
                "37i9dQZF1DX3rxVfibe1L0",
                "37i9dQZF1DX7KNKjOK0o75",
            ],
        ),
        // Dance Party, Dance Hits, All Out 90s
        Mood::Party => (
            "party",
            &[
                "37i9dQZF1DXaXB8fQg7xif",
                "37i9dQZF1DX0BcQWzuB7ZO",
                "37i9dQZF1DXbTxeAdrVG2l",
            ],
        ),
        // Workout, Beast Mode, Power Hour
        Mood::Workout => (
            "workout",
            &[
                "37i9dQZF1DX70RN3TfWWJh",
                "37i9dQZF1DX76Wlfdnj7AP",
                "37i9dQZF1DX32NsLKyzScr",
            ],
        ),
        // Dinner with Friends, Dinner Music, Jazz in the Background
        Mood::Dinner => (
            "dinner",
            &[
                "37i9dQZF1DX4xuWVBs4FgJ",
                "37i9dQZF1DXatMjChPKgBk",
                "37i9dQZF1DWV7EzJMK2FUI",
            ],
        ),
        // calm vibes, Peaceful Piano, Totally Stress Free
        Mood::Calm => (
            "calm",
            &[
                "37i9dQZF1DX1s9knjP51Oa",
                "37i9dQZF1DX4sWSpwq3LiO",
                "37i9dQZF1DWT7XSlwvR1ar",
            ],
        ),
        // Sleep, Deep Sleep
        Mood::Sleep => (
            "sleep",
            &["37i9dQZF1DWZd79rJ6a7lp", "37i9dQZF1DWYcDQ1hSjOpY"],
        ),
        // Sad Songs, sad hour, Life Sucks
        Mood::Sad => (
            "sad songs",
            &[
                "37i9dQZF1DX7qK8ma5wgG1",
                "37i9dQZF1DWSqBruwoIXkA",
                "37i9dQZF1DX3YSRoSdA634",
            ],
        ),
        // Classic Road Trip Songs
        Mood::RoadTrip => ("road trip", &["37i9dQZF1DX9wC1KY45plY"]),
    }
}

/// Playlists for a mood.
#[derive(Debug)]
pub struct Moody {
    pub page: Page<Entry>,
    /// `false` when some could not be looked up this time.
    pub is_whole: bool,
}

impl Spotify {
    /// The first part starts with playlists by Spotify.
    pub async fn mood(&self, mood: Mood, offset: u32) -> Result<Moody, SpotifyError> {
        let (text, known) = sources(mood);
        let known = if offset == 0 { known } else { &[] };
        let ((known, is_whole), found) = tokio::join!(
            self.all_by_spotify(known),
            self.playlists_about(text, offset)
        );
        let found = found?;
        let is_new = |entry: &Entry| known.iter().all(|known| known.uri != entry.uri);
        let found_items = found.items.into_iter().filter(is_new);
        let items = known.iter().cloned().chain(found_items).collect();
        let page = Page { items, ..found };
        Ok(Moody { page, is_whole })
    }

    /// Playlists of Spotify's own, and whether only those are missing that are gone.
    async fn all_by_spotify(&self, ids: &[&'static str]) -> (Vec<Entry>, bool) {
        let mut asked = JoinSet::new();
        for (place, &id) in ids.iter().enumerate() {
            let Ok(uri) = format!("spotify:playlist:{id}").parse::<MediaUri>() else {
                continue;
            };
            let spotify = self.clone();
            asked.spawn(async move {
                let entry = spotify.by_spotify(uri).await;
                let entry =
                    entry.inspect_err(|error| tracing::warn!(id, %error, "a playlist is left out"));
                (place, entry)
            });
        }
        let mut found = asked.join_all().await;
        found.sort_by_key(|(place, _)| *place);
        let is_settled = |entry: &Result<_, _>| {
            matches!(
                entry,
                Ok(_) | Err(SpotifyError::Refused { status: 404, .. })
            )
        };
        let is_whole = found.iter().all(|(_, entry)| is_settled(entry));
        let entries = found.into_iter().filter_map(|(_, entry)| entry.ok());
        (entries.collect(), is_whole)
    }

    pub(crate) async fn by_spotify(&self, uri: MediaUri) -> Result<Entry, SpotifyError> {
        let shared = self.shared(&uri).await?;
        Ok(Entry {
            uri,
            title: shared.title,
            subtitle: "Spotify".into(),
            art_url: shared.thumbnail_url,
            can_change: false,
            is_own: Some(false),
        })
    }

    pub(crate) async fn playlists_about(
        &self,
        text: &str,
        offset: u32,
    ) -> Result<Page<Entry>, SpotifyError> {
        let call = Call::get("/search")
            .query("q", text)
            .query("type", "playlist")
            .query("limit", SEARCH_LIMIT)
            .query("offset", offset);
        let (found, account) = tokio::join!(self.fetch::<Found>(call), self.account_id());
        let playlists = found?.playlists.unwrap_or_default();
        let account = account.ok();
        let page = playlists.page(|playlist: Collection| Some(playlist.entry_for(account)));
        let next = page.next.filter(|next| next + SEARCH_LIMIT <= SEARCH_END);
        Ok(Page { next, ..page })
    }
}
