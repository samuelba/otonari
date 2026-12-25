//! What this browser remembers.

use leptos::prelude::window;
use otonari_core::client::Searches;
use otonari_core::{Entry, MediaUri, OutputId, ProfileId};
use serde::{Deserialize, Serialize};

/// Also read by `index.html`, before anything is drawn.
const KEY: &str = "otonari";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub appearance: Appearance,
    /// The bars of a room that plays do not move.
    pub still_bars: bool,
    /// Whose library is shown.
    pub viewer: Option<ProfileId>,
    /// Where music plays.
    pub output: Option<OutputId>,
    /// The first-start screen was left, maybe without a Spotify account.
    pub welcomed: bool,
    pub searches: Searches,
}

impl Prefs {
    /// Starts over when nothing is stored or it is damaged.
    pub fn load() -> Self {
        let storage = window().local_storage().ok().flatten();
        let text = storage.and_then(|storage| storage.get_item(KEY).ok().flatten());
        text.and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Browsers may refuse, for example in a private window. Then it lasts as long as the page.
    pub fn save(&self) {
        let storage = window().local_storage().ok().flatten();
        if let (Some(storage), Ok(text)) = (storage, serde_json::to_string(self)) {
            let _ = storage.set_item(KEY, &text);
        }
    }
}

/// Remembers what is behind a link, so that its page has a title when it is loaded again. Only for
/// `viewer`: a playlist of one person is not another one's.
pub fn remember(viewer: &ProfileId, entry: &Entry) {
    // Its name has to be looked up.
    if entry.title.is_empty() {
        return;
    }
    let storage = window().session_storage().ok().flatten();
    if let (Some(storage), Ok(text)) = (storage, serde_json::to_string(entry)) {
        let _ = storage.set_item(&key(viewer, &entry.uri), &text);
    }
}

pub fn recall(viewer: &ProfileId, uri: &MediaUri) -> Option<Entry> {
    let storage = window().session_storage().ok().flatten()?;
    let text = storage.get_item(&key(viewer, uri)).ok().flatten()?;
    serde_json::from_str(&text).ok()
}

/// Forgets what `viewer` saw, because they have another account now.
pub fn forget(viewer: &ProfileId) {
    let Some(storage) = window().session_storage().ok().flatten() else {
        return;
    };
    let count = storage.length().unwrap_or_default();
    let keys = (0..count).filter_map(|place| storage.key(place).ok().flatten());
    let start = format!("{viewer} ");
    let theirs: Vec<_> = keys.filter(|key| key.starts_with(&start)).collect();
    for key in theirs {
        let _ = storage.remove_item(&key);
    }
}

fn key(viewer: &ProfileId, uri: &MediaUri) -> String {
    format!("{viewer} {}", String::from(uri.clone()))
}
