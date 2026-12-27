//! Answers questions about Spotify and the libraries of the household.

use otonari_core::{
    Answer, Edit, MediaKind, MediaUri, Page, Period, PlaylistChange, ProfileId, Query,
};
use otonari_spotify::{Spotify, SpotifyError};

use crate::EngineError;
use crate::engine::Engine;

impl Engine {
    /// Asks Spotify with the account of `profile`, unless the answer is known and rarely changes.
    pub async fn ask(&self, profile: &ProfileId, query: &Query) -> Result<Answer, EngineError> {
        let spotify = self.spotify(profile)?;
        let rarely_changes = rarely_changes(query);
        if rarely_changes && let Some(known) = self.shared.cache.list(profile, query).await {
            return Ok(known);
        }
        let answer = answer(&spotify, query).await;
        let (answer, is_whole) =
            answer.map_err(|error| self.shared.failed(profile, &spotify, error))?;
        if rarely_changes && is_whole {
            self.shared
                .keep_list(profile, &spotify, query, &answer)
                .await;
        }
        Ok(answer)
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

/// Whether nobody notices when the answer is half a day old. What people change themselves, here or
/// in another app, is not among it.
fn rarely_changes(query: &Query) -> bool {
    match query {
        Query::TopTracks { .. }
        | Query::TopArtists
        | Query::Mood { .. }
        | Query::Station { .. }
        | Query::ArtistAlbums { .. } => true,
        Query::Tracks { of, .. } => of.kind() == MediaKind::Album,
        Query::Search { .. }
        | Query::LikedTracks { .. }
        | Query::SavedAlbums { .. }
        | Query::Playlists { .. }
        | Query::RecentTracks
        | Query::FollowedArtists
        | Query::AreSaved { .. } => false,
    }
}

/// The answer, and whether nothing is missing in it.
async fn answer(spotify: &Spotify, query: &Query) -> Result<(Answer, bool), SpotifyError> {
    let mut is_whole = true;
    let whole = |items| Page {
        items,
        next: None,
        order: None,
    };
    let answer = match query {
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
        Query::FollowedArtists => Answer::Entries(Page {
            items: spotify.followed_artists().await?,
            next: None,
            order: None,
        }),
        Query::Mood { mood, offset } => {
            let found = spotify.mood(*mood, *offset).await?;
            is_whole = found.is_whole;
            Answer::Entries(found.page)
        }
        Query::Station { of } => Answer::Tracks(whole(spotify.station(of).await?)),
        Query::Tracks { of, offset } => Answer::Tracks(spotify.tracks(of, *offset).await?),
        Query::ArtistAlbums { artist, offset } => {
            Answer::Entries(spotify.artist_albums(artist, *offset).await?)
        }
        Query::AreSaved { media } => Answer::Saved(spotify.are_saved(media).await?),
    };
    Ok((answer, is_whole))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_album_stays_the_same_and_a_playlist_does_not() {
        let tracks = |kind: &str| Query::Tracks {
            of: format!("spotify:{kind}:{}", "a".repeat(22))
                .parse()
                .unwrap(),
            offset: 0,
        };
        assert!(rarely_changes(&tracks("album")));
        assert!(!rarely_changes(&tracks("playlist")));
    }
}
