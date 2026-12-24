//! Search, the account's library, and what is inside albums, artists and playlists.

use otonari_core::{Entry, Item, MediaKind, MediaUri, Order, Page, Rearrangement, SearchResults};
use reqwest::Method;
use serde::Deserialize;
use serde_json::json;

use crate::client::Call;
use crate::wire::{Collection, Paging, Rights, Row, Saved, Track, Versioned};
use crate::{Spotify, SpotifyError};

/// The most Spotify returns per request.
const SEARCH_LIMIT: u32 = 10;
const ARTIST_ALBUMS_LIMIT: u32 = 10;
const LIMIT: u32 = 50;
const PLAYLIST_LIMIT: u32 = 100;
const LIBRARY_BATCH: usize = 40;
const PLAYLIST_BATCH: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Account {
    pub id: String,
    pub display_name: Option<String>,
}

/// How far back favorites are counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Period {
    /// About four weeks.
    Weeks,
    /// About six months.
    #[default]
    Months,
    /// About a year.
    Year,
}

impl Period {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Weeks => "short_term",
            Self::Months => "medium_term",
            Self::Year => "long_term",
        }
    }
}

#[derive(Deserialize)]
struct Found {
    tracks: Option<Paging>,
    albums: Option<Paging>,
    artists: Option<Paging>,
    playlists: Option<Paging>,
}

#[derive(Deserialize)]
struct Created {
    uri: MediaUri,
}

impl Spotify {
    pub async fn account(&self) -> Result<Account, SpotifyError> {
        self.fetch(Call::get("/me")).await
    }

    /// The ten best matches of each kind, starting at `offset`.
    pub async fn search(&self, text: &str, offset: u32) -> Result<SearchResults, SpotifyError> {
        if text.trim().is_empty() {
            return Ok(SearchResults::default());
        }
        let call = Call::get("/search")
            .query("q", text)
            .query("type", "track,album,artist,playlist")
            .query("limit", SEARCH_LIMIT)
            .query("offset", offset);
        let found: Found = self.fetch(call).await?;
        let entries = |paging: Option<Paging>| {
            paging.map_or_else(Vec::new, |paging| paging.page(entry).items)
        };
        Ok(SearchResults {
            tracks: found
                .tracks
                .map_or_else(Vec::new, |paging| paging.page(Track::playable).items),
            albums: entries(found.albums),
            artists: entries(found.artists),
            playlists: entries(found.playlists),
        })
    }

    pub async fn liked_tracks(&self, offset: u32) -> Result<Page<Item>, SpotifyError> {
        let page = self.list("/me/tracks", LIMIT, offset).await?;
        Ok(page.page(Row::playable))
    }

    pub async fn saved_albums(&self, offset: u32) -> Result<Page<Entry>, SpotifyError> {
        let page = self.list("/me/albums", LIMIT, offset).await?;
        Ok(page.page(|saved: Saved| Some(saved.album.entry())))
    }

    pub async fn playlists(&self, offset: u32) -> Result<Page<Entry>, SpotifyError> {
        let page = self.list("/me/playlists", LIMIT, offset).await?;
        Ok(page.page(entry))
    }

    pub async fn recent_tracks(&self) -> Result<Vec<Item>, SpotifyError> {
        let call = Call::get("/me/player/recently-played").query("limit", LIMIT);
        let page: Paging = self.fetch(call).await?;
        Ok(page.page(Row::playable).items)
    }

    pub async fn top_tracks(&self, period: Period) -> Result<Vec<Item>, SpotifyError> {
        Ok(self
            .top("tracks", period)
            .await?
            .page(Track::playable)
            .items)
    }

    pub async fn top_artists(&self, period: Period) -> Result<Vec<Entry>, SpotifyError> {
        Ok(self.top("artists", period).await?.page(entry).items)
    }

    /// What is inside an album or playlist. Spotify hides its own playlists from apps and answers
    /// with "not found"; they can still be played.
    pub async fn tracks(&self, of: &MediaUri, offset: u32) -> Result<Page<Item>, SpotifyError> {
        let id = of.id();
        match of.kind() {
            MediaKind::Playlist => {
                let path = format!("/playlists/{id}/items");
                let list = self.list(&path, PLAYLIST_LIMIT, offset);
                let (list, version) = if offset == 0 {
                    tokio::join!(list, self.version_to_change(id))
                } else {
                    (list.await, None)
                };
                let (page, places) = list?.placed(Row::playable);
                let order = Some(Order { places, version });
                Ok(Page { order, ..page })
            }
            MediaKind::Album => {
                let path = format!("/albums/{id}/tracks");
                let (album, tracks) = tokio::try_join!(
                    self.fetch::<Collection>(Call::get(format!("/albums/{id}"))),
                    self.list(&path, LIMIT, offset)
                )?;
                let album = album.entry();
                Ok(tracks.page(|track: Track| {
                    Some(Item {
                        album: album.title.clone(),
                        art_url: album.art_url.clone(),
                        ..track.playable()?
                    })
                }))
            }
            kind => Err(SpotifyError::Unsupported(kind)),
        }
    }

    pub async fn artist_albums(
        &self,
        artist: &MediaUri,
        offset: u32,
    ) -> Result<Page<Entry>, SpotifyError> {
        if artist.kind() != MediaKind::Artist {
            return Err(SpotifyError::Unsupported(artist.kind()));
        }
        let call = Call::get(format!("/artists/{}/albums", artist.id()))
            .query("include_groups", "album,single")
            .query("limit", ARTIST_ALBUMS_LIMIT)
            .query("offset", offset);
        Ok(self.fetch::<Paging>(call).await?.page(entry))
    }

    /// Adds to the library or takes out of it.
    pub async fn set_saved(&self, media: &[MediaUri], saved: bool) -> Result<(), SpotifyError> {
        let method = if saved { Method::PUT } else { Method::DELETE };
        for batch in media.chunks(LIBRARY_BATCH) {
            let call = Call::new(method.clone(), "/me/library").query("uris", joined(batch));
            self.send(call).await?;
        }
        Ok(())
    }

    /// Whether each of `media` is in the library, in the same order.
    pub async fn are_saved(&self, media: &[MediaUri]) -> Result<Vec<bool>, SpotifyError> {
        let mut saved = Vec::with_capacity(media.len());
        for batch in media.chunks(LIBRARY_BATCH) {
            let call = Call::get("/me/library/contains").query("uris", joined(batch));
            let answer: Vec<bool> = self.fetch(call).await?;
            if answer.len() != batch.len() {
                return Err(SpotifyError::Unexpected("wrong number of answers".into()));
            }
            saved.extend(answer);
        }
        Ok(saved)
    }

    /// Makes a private playlist.
    pub async fn create_playlist(
        &self,
        name: &str,
        tracks: &[MediaUri],
    ) -> Result<MediaUri, SpotifyError> {
        let call =
            Call::new(Method::POST, "/me/playlists").body(json!({"name": name, "public": false}));
        let Created { uri } = self.fetch(call).await?;
        self.add_to_playlist(&uri, tracks).await?;
        Ok(uri)
    }

    pub async fn add_to_playlist(
        &self,
        playlist: &MediaUri,
        tracks: &[MediaUri],
    ) -> Result<(), SpotifyError> {
        if playlist.kind() != MediaKind::Playlist {
            return Err(SpotifyError::Unsupported(playlist.kind()));
        }
        for batch in tracks.chunks(PLAYLIST_BATCH) {
            let path = format!("/playlists/{}/items", playlist.id());
            self.send(Call::new(Method::POST, path).body(json!({"uris": batch})))
                .await?;
        }
        Ok(())
    }

    /// Puts a track of a playlist somewhere else. Returns the new version of the playlist.
    pub async fn rearrange(&self, change: &Rearrangement) -> Result<String, SpotifyError> {
        let playlist = &change.playlist;
        if playlist.kind() != MediaKind::Playlist {
            return Err(SpotifyError::Unsupported(playlist.kind()));
        }
        let path = format!("/playlists/{}/items", playlist.id());
        let call = Call::new(Method::PUT, path).body(json!({
            "range_start": change.position,
            "insert_before": change.before,
            "snapshot_id": change.version,
        }));
        let Versioned { snapshot_id } = self.fetch(call).await?;
        Ok(snapshot_id)
    }

    /// The version of a playlist that this account may change. Its tracks can be shown without
    /// knowing that.
    async fn version_to_change(&self, id: &str) -> Option<String> {
        let call = Call::get(format!("/playlists/{id}"))
            .query("fields", "snapshot_id,collaborative,owner.id");
        let (rights, account) = tokio::join!(self.fetch::<Rights>(call), self.account_id());
        let rights = rights.ok()?;
        let is_allowed = rights.collaborative || account.is_ok_and(|id| rights.owner.id == id);
        is_allowed.then_some(rights.snapshot_id)
    }

    async fn list(&self, path: &str, limit: u32, offset: u32) -> Result<Paging, SpotifyError> {
        let call = Call::get(path)
            .query("limit", limit)
            .query("offset", offset);
        self.fetch(call).await
    }

    async fn top(&self, kind: &str, period: Period) -> Result<Paging, SpotifyError> {
        let call = Call::get(format!("/me/top/{kind}"))
            .query("time_range", period.as_str())
            .query("limit", LIMIT);
        self.fetch(call).await
    }
}

#[allow(clippy::unnecessary_wraps)]
fn entry(collection: Collection) -> Option<Entry> {
    Some(collection.entry())
}

fn joined(media: &[MediaUri]) -> String {
    let uris: Vec<_> = media.iter().map(ToString::to_string).collect();
    uris.join(",")
}
