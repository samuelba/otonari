//! Search, the account's library, and what is inside albums, artists and playlists.

use otonari_core::{
    Edit, Entry, Item, MediaKind, MediaUri, Order, Page, Period, PlaylistChange, PlaylistName,
    SearchResults, Step,
};
use reqwest::Method;
use serde::Deserialize;
use serde_json::json;

use crate::client::Call;
use crate::wire::{Collection, Followed, Paging, Rights, Row, Saved, Track, Versioned};
use crate::{Spotify, SpotifyError};

/// The most Spotify returns per request.
pub(crate) const SEARCH_LIMIT: u32 = 10;
const ARTIST_ALBUMS_LIMIT: u32 = 10;
const LIMIT: u32 = 50;
pub(crate) const PLAYLIST_LIMIT: u32 = 100;
const LIBRARY_BATCH: usize = 40;
const PLAYLIST_BATCH: usize = 100;
/// More would take too much of the allowance.
const MOST_ADDED: usize = 2000;
const MOST_FOLLOWED_PAGES: u32 = 20;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Account {
    pub id: String,
    pub display_name: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct Found {
    tracks: Option<Paging>,
    albums: Option<Paging>,
    artists: Option<Paging>,
    pub(crate) playlists: Option<Paging>,
}

#[derive(Deserialize)]
struct Created {
    uri: MediaUri,
}

impl Spotify {
    pub async fn account(&self) -> Result<Account, SpotifyError> {
        self.fetch(Call::get("/me")).await
    }

    /// The ten best matches of each kind, starting at `offset`. For a link or a URI: only that.
    pub async fn search(&self, text: &str, offset: u32) -> Result<SearchResults, SpotifyError> {
        if text.trim().is_empty() {
            return Ok(SearchResults::default());
        }
        if let Ok(media) = text.trim().parse() {
            return match offset {
                0 => self.look_up(&media).await,
                _ => Ok(SearchResults::default()),
            };
        }
        let call = Call::get("/search")
            .query("q", text)
            .query("type", "track,album,artist,playlist")
            .query("limit", SEARCH_LIMIT)
            .query("offset", offset);
        let (found, account) = tokio::join!(self.fetch::<Found>(call), self.account_id());
        let (found, account) = (found?, account.ok());
        let entries = |paging: Option<Paging>| {
            paging.map_or_else(Vec::new, |paging| paging.page(entry).items)
        };
        Ok(SearchResults {
            tracks: found
                .tracks
                .map_or_else(Vec::new, |paging| paging.page(Track::playable).items),
            albums: entries(found.albums),
            artists: entries(found.artists),
            playlists: found.playlists.map_or_else(Vec::new, |paging| {
                let playlist = |playlist: Collection| Some(playlist.entry_for(account));
                paging.page(playlist).items
            }),
        })
    }

    /// What is known about `media`. Nothing if it does not exist.
    async fn look_up(&self, media: &MediaUri) -> Result<SearchResults, SpotifyError> {
        let kind = media.kind();
        if kind == MediaKind::Show {
            return Err(SpotifyError::Unsupported(kind));
        }
        let call = Call::get(format!("/{}s/{}", kind.as_str(), media.id()));
        let mut found = SearchResults::default();
        let looked = async {
            match kind {
                MediaKind::Track | MediaKind::Episode => {
                    found.tracks.push(self.fetch::<Track>(call).await?.item());
                }
                MediaKind::Playlist => found.playlists.push(self.playlist(media, call).await?),
                MediaKind::Artist => found
                    .artists
                    .push(self.fetch::<Collection>(call).await?.entry()),
                _ => found
                    .albums
                    .push(self.fetch::<Collection>(call).await?.entry()),
            }
            Ok(())
        };
        match looked.await {
            Err(SpotifyError::Refused { status: 404, .. }) => Ok(SearchResults::default()),
            looked => looked.map(|()| found),
        }
    }

    /// Asks where links lead when Spotify hides it, as it does with some of its own.
    async fn playlist(&self, uri: &MediaUri, call: Call) -> Result<Entry, SpotifyError> {
        let call = call.query("fields", "uri,name,images,owner,collaborative");
        let (playlist, account) = tokio::join!(self.fetch::<Collection>(call), self.account_id());
        match playlist {
            Ok(playlist) => Ok(playlist.entry_for(account.ok())),
            Err(SpotifyError::Refused { status: 404, .. }) => {
                let shared = self.by_spotify(uri.clone()).await?;
                // Private ones may be hidden as well.
                let subtitle = String::new();
                Ok(Entry { subtitle, ..shared })
            }
            Err(error) => Err(error),
        }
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
        let page = self.list("/me/playlists", LIMIT, offset);
        let (page, account) = tokio::join!(page, self.account_id());
        // They can be shown without knowing whose they are.
        let account = account.ok();
        Ok(page?.page(|playlist: Collection| Some(playlist.entry_for(account))))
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

    /// The first thousand, by name. Spotify has them in no useful order.
    pub async fn followed_artists(&self) -> Result<Vec<Entry>, SpotifyError> {
        let mut artists = Vec::new();
        let mut after = None;
        for _ in 0..MOST_FOLLOWED_PAGES {
            let mut call = Call::get("/me/following")
                .query("type", "artist")
                .query("limit", LIMIT);
            if let Some(after) = after {
                call = call.query("after", after);
            }
            let page = self.fetch::<Followed>(call).await?.artists;
            after = page.after();
            artists.extend(page.page(entry).items);
            if after.is_none() {
                break;
            }
        }
        artists.sort_by_cached_key(|artist| artist.title.to_lowercase());
        Ok(artists)
    }

    /// What is inside an album or playlist. Spotify's own playlists are [`SpotifyError::Hidden`].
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
                let (page, places) = list.map_err(hidden)?.placed(Row::playable);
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

    /// Makes, renames or fills a playlist. Returns which one.
    pub async fn edit(&self, edit: &Edit) -> Result<MediaUri, SpotifyError> {
        match edit {
            Edit::Create { name, media } => {
                // First, so that no empty playlist is left when this fails.
                let tracks = self.tracks_in(media.as_slice()).await?;
                self.create_playlist(name, &tracks).await
            }
            Edit::Rename { playlist, name } => {
                let path = playlist_path(playlist)?;
                let call = Call::new(Method::PUT, path).body(json!({"name": name}));
                self.send(call).await?;
                Ok(playlist.clone())
            }
            Edit::Add { playlist, media } => {
                let tracks = self.tracks_in(media.as_slice()).await?;
                self.add_to_playlist(playlist, &tracks).await?;
                Ok(playlist.clone())
            }
        }
    }

    /// `media` with the tracks of albums and playlists instead of these.
    async fn tracks_in(&self, media: &[MediaUri]) -> Result<Vec<MediaUri>, SpotifyError> {
        let mut tracks = Vec::with_capacity(media.len());
        for uri in media {
            if matches!(uri.kind(), MediaKind::Track | MediaKind::Episode) {
                tracks.push(uri.clone());
                continue;
            }
            let mut next = Some(0);
            while let Some(offset) = next {
                let page = self.tracks(uri, offset).await?;
                tracks.extend(page.items.into_iter().filter_map(|item| item.uri));
                next = page.next;
                if tracks.len() > MOST_ADDED {
                    return Err(SpotifyError::TooMany(MOST_ADDED));
                }
            }
        }
        Ok(tracks)
    }

    async fn create_playlist(
        &self,
        name: &PlaylistName,
        tracks: &[MediaUri],
    ) -> Result<MediaUri, SpotifyError> {
        let call =
            Call::new(Method::POST, "/me/playlists").body(json!({"name": name, "public": false}));
        let Created { uri } = self.fetch(call).await?;
        let added = self.add_to_playlist(&uri, tracks).await;
        added.map_err(incomplete)?;
        Ok(uri)
    }

    async fn add_to_playlist(
        &self,
        playlist: &MediaUri,
        tracks: &[MediaUri],
    ) -> Result<(), SpotifyError> {
        let path = format!("{}/items", playlist_path(playlist)?);
        for (index, batch) in tracks.chunks(PLAYLIST_BATCH).enumerate() {
            let call = Call::new(Method::POST, &*path).body(json!({"uris": batch}));
            let added = self.send(call).await;
            added.map_err(|error| if index > 0 { incomplete(error) } else { error })?;
        }
        Ok(())
    }

    /// Moves a track of a playlist or takes it out. Returns the new version of the playlist.
    pub async fn change_playlist(&self, change: &PlaylistChange) -> Result<String, SpotifyError> {
        let path = format!("{}/items", playlist_path(&change.playlist)?);
        let version = &change.version;
        let call = match &change.step {
            Step::Move { position, before } => Call::new(Method::PUT, path).body(json!({
                "range_start": position,
                "insert_before": before,
                "snapshot_id": version,
            })),
            Step::Remove { track } => Call::new(Method::DELETE, path).body(json!({
                "items": [{"uri": track}],
                "snapshot_id": version,
            })),
        };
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

    pub(crate) async fn list(
        &self,
        path: &str,
        limit: u32,
        offset: u32,
    ) -> Result<Paging, SpotifyError> {
        let call = Call::get(path)
            .query("limit", limit)
            .query("offset", offset);
        self.fetch(call).await
    }

    async fn top(&self, kind: &str, period: Period) -> Result<Paging, SpotifyError> {
        let call = Call::get(format!("/me/top/{kind}"))
            .query("time_range", time_range(period))
            .query("limit", LIMIT);
        self.fetch(call).await
    }
}

const fn time_range(period: Period) -> &'static str {
    match period {
        Period::Weeks => "short_term",
        Period::Months => "medium_term",
        Period::Year => "long_term",
    }
}

#[allow(clippy::unnecessary_wraps)]
fn entry(collection: Collection) -> Option<Entry> {
    Some(collection.entry())
}

fn playlist_path(playlist: &MediaUri) -> Result<String, SpotifyError> {
    match playlist.kind() {
        MediaKind::Playlist => Ok(format!("/playlists/{}", playlist.id())),
        kind => Err(SpotifyError::Unsupported(kind)),
    }
}

fn incomplete(error: SpotifyError) -> SpotifyError {
    match error {
        error @ SpotifyError::Incomplete(_) => error,
        error => SpotifyError::Incomplete(Box::new(error)),
    }
}

fn hidden(error: SpotifyError) -> SpotifyError {
    match error {
        SpotifyError::Refused { status: 404, .. } => SpotifyError::Hidden,
        error => error,
    }
}

fn joined(media: &[MediaUri]) -> String {
    let uris: Vec<_> = media.iter().map(ToString::to_string).collect();
    uris.join(",")
}
