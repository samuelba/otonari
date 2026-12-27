//! Spotify's JSON. Fields that Spotify may leave out have defaults, and entries that cannot be used
//! are dropped, so that one odd playlist does not hide the others.

use otonari_core::{Entry, Item, MediaUri, Page};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// Album art is shown at up to 640 px, lists use the smallest above this.
const ART_WIDTH: u32 = 300;

#[derive(Default, Deserialize)]
pub struct Paging {
    #[serde(default)]
    items: Vec<Value>,
    #[serde(default)]
    offset: u32,
    #[serde(default)]
    next: Option<String>,
    #[serde(default)]
    cursors: Option<Cursors>,
}

/// What some lists have instead of an offset.
#[derive(Default, Deserialize)]
struct Cursors {
    after: Option<String>,
}

#[derive(Deserialize)]
pub struct Followed {
    pub artists: Paging,
}

impl Paging {
    /// Where the next part starts, for lists without an offset.
    pub fn after(&self) -> Option<String> {
        self.cursors.as_ref()?.after.clone()
    }

    pub fn page<W: DeserializeOwned, T>(self, convert: impl Fn(W) -> Option<T>) -> Page<T> {
        self.placed(convert).0
    }

    /// Also tells where each item is in the whole list.
    pub fn placed<W: DeserializeOwned, T>(
        self,
        convert: impl Fn(W) -> Option<T>,
    ) -> (Page<T>, Vec<u32>) {
        let read = u32::try_from(self.items.len()).unwrap_or(u32::MAX);
        let next = self
            .next
            .filter(|_| read > 0)
            .map(|_| self.offset.saturating_add(read));
        let (places, items) = (self.offset..)
            .zip(self.items)
            .filter_map(|(place, item)| {
                let item = serde_json::from_value(item).ok()?;
                Some((place, convert(item)?))
            })
            .unzip();
        let page = Page {
            items,
            next,
            order: None,
        };
        (page, places)
    }
}

#[derive(Default, Deserialize)]
pub struct Named {
    #[serde(default)]
    pub name: String,
}

#[derive(Default, Deserialize)]
pub struct Image {
    pub url: String,
    pub width: Option<u32>,
}

#[derive(Default, Deserialize)]
pub struct Album {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub images: Option<Vec<Image>>,
}

#[derive(Deserialize)]
pub struct Track {
    uri: String,
    name: String,
    #[serde(default)]
    artists: Vec<Named>,
    album: Option<Album>,
    /// What an episode has instead of an album.
    show: Option<Album>,
    duration_ms: Option<u64>,
}

impl Track {
    /// The one who is named first.
    pub fn artist(&self) -> &str {
        self.artists.first().map_or("", |artist| &artist.name)
    }

    pub fn item(self) -> Item {
        let album = self.album.or(self.show).unwrap_or_default();
        Item {
            uri: self.uri.parse().ok(),
            title: self.name,
            artist: names(&self.artists),
            album: album.name,
            art_url: art(album.images),
            duration_ms: self.duration_ms,
        }
    }

    /// `None` for files from someone's own disk, which nothing else can play.
    pub fn playable(self) -> Option<Item> {
        Some(self.item()).filter(|item| item.uri.is_some())
    }
}

/// A track with a wrapper that says when it was saved or played. Playlists call it `item` and may
/// still send the older `track` next to it.
#[derive(Deserialize)]
pub struct Row {
    item: Option<Value>,
    track: Option<Value>,
}

impl Row {
    pub fn content(self) -> Option<Track> {
        serde_json::from_value(self.item.or(self.track)?).ok()
    }

    pub fn playable(self) -> Option<Item> {
        self.content()?.playable()
    }
}

#[derive(Deserialize)]
pub struct Saved {
    pub album: Collection,
}

#[derive(Deserialize)]
pub struct Owner {
    id: Option<String>,
    display_name: Option<String>,
}

#[derive(Deserialize)]
pub struct Versioned {
    pub snapshot_id: String,
}

#[derive(Deserialize)]
pub struct OwnerId {
    pub id: String,
}

/// What a link shows in a chat.
#[derive(Deserialize)]
pub struct Shared {
    pub title: String,
    pub thumbnail_url: Option<String>,
}

/// Who may change a playlist, and which version it is.
#[derive(Deserialize)]
pub struct Rights {
    pub snapshot_id: String,
    pub owner: OwnerId,
    #[serde(default)]
    pub collaborative: bool,
}

/// An album, artist or playlist.
#[derive(Deserialize)]
pub struct Collection {
    uri: MediaUri,
    name: String,
    #[serde(default)]
    images: Option<Vec<Image>>,
    #[serde(default)]
    artists: Vec<Named>,
    owner: Option<Owner>,
    #[serde(default)]
    collaborative: bool,
}

impl Collection {
    /// For a playlist: also tells whose it is, seen from the account called `id`.
    pub fn entry_for(self, id: Option<&str>) -> Entry {
        let owner = self.owner.as_ref().and_then(|owner| owner.id.as_deref());
        let is_own = owner.zip(id).map(|(owner, id)| owner == id);
        Entry {
            can_change: self.collaborative || is_own == Some(true),
            is_own,
            ..self.entry()
        }
    }

    pub fn entry(self) -> Entry {
        let owner = self.owner.and_then(|owner| owner.display_name);
        Entry {
            uri: self.uri,
            title: self.name,
            subtitle: owner.unwrap_or_else(|| names(&self.artists)),
            art_url: art(self.images),
            can_change: false,
            is_own: None,
        }
    }
}

fn names(artists: &[Named]) -> String {
    let names: Vec<_> = artists.iter().map(|artist| artist.name.as_str()).collect();
    names.join(", ")
}

/// The smallest picture that is still sharp, or else the largest.
fn art(images: Option<Vec<Image>>) -> Option<String> {
    images?
        .into_iter()
        .min_by_key(|image| {
            let width = image.width.unwrap_or(ART_WIDTH);
            (width < ART_WIDTH, width.abs_diff(ART_WIDTH))
        })
        .map(|image| image.url)
}
