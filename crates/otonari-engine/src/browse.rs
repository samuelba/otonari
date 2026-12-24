//! Answers questions about Spotify and the libraries of the household.

use otonari_core::{Answer, Edit, MediaUri, Page, Period, PlaylistChange, ProfileId, Query};
use otonari_spotify::{Spotify, SpotifyError};

use crate::EngineError;
use crate::engine::Engine;

impl Engine {
    /// Asks Spotify with the account of `profile`.
    pub async fn ask(&self, profile: &ProfileId, query: &Query) -> Result<Answer, EngineError> {
        let spotify = self.spotify(profile)?;
        let answer = answer(&spotify, query).await;
        answer.map_err(|error| self.shared.failed(profile, &spotify, error))
    }

    /// Adds `media` to the library of `profile`, or removes it.
    pub async fn save(
        &self,
        profile: &ProfileId,
        media: &[MediaUri],
        saved: bool,
    ) -> Result<(), EngineError> {
        let spotify = self.spotify(profile)?;
        let done = spotify.set_saved(media, saved).await;
        done.map_err(|error| self.shared.failed(profile, &spotify, error))
    }

    /// Changes the tracks of a playlist with the account of `profile`. Returns its new version.
    pub async fn change_playlist(
        &self,
        profile: &ProfileId,
        change: &PlaylistChange,
    ) -> Result<String, EngineError> {
        let spotify = self.spotify(profile)?;
        let done = spotify.change_playlist(change).await;
        done.map_err(|error| self.shared.failed(profile, &spotify, error))
    }

    /// Makes, renames or fills a playlist with the account of `profile`. Returns which one.
    pub async fn edit(&self, profile: &ProfileId, edit: &Edit) -> Result<MediaUri, EngineError> {
        let spotify = self.spotify(profile)?;
        let done = spotify.edit(edit).await;
        done.map_err(|error| self.shared.failed(profile, &spotify, error))
    }
}

async fn answer(spotify: &Spotify, query: &Query) -> Result<Answer, SpotifyError> {
    let whole = |items| Page {
        items,
        next: None,
        order: None,
    };
    Ok(match query {
        Query::Search { text, offset } => Answer::Found(spotify.search(text, *offset).await?),
        Query::LikedTracks { offset } => Answer::Tracks(spotify.liked_tracks(*offset).await?),
        Query::SavedAlbums { offset } => Answer::Entries(spotify.saved_albums(*offset).await?),
        Query::Playlists { offset } => Answer::Entries(spotify.playlists(*offset).await?),
        Query::RecentTracks => Answer::Tracks(whole(spotify.recent_tracks().await?)),
        Query::TopTracks { period } => Answer::Tracks(whole(spotify.top_tracks(*period).await?)),
        Query::TopArtists => Answer::Entries(Page {
            items: spotify.top_artists(Period::default()).await?,
            next: None,
            order: None,
        }),
        Query::Mood { mood, offset } => Answer::Entries(spotify.mood(*mood, *offset).await?),
        Query::Station { of } => Answer::Tracks(whole(spotify.station(of).await?)),
        Query::Tracks { of, offset } => Answer::Tracks(spotify.tracks(of, *offset).await?),
        Query::ArtistAlbums { artist, offset } => {
            Answer::Entries(spotify.artist_albums(artist, *offset).await?)
        }
        Query::AreSaved { media } => Answer::Saved(spotify.are_saved(media).await?),
    })
}
