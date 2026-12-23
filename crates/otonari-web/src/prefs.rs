//! What this browser remembers.

use leptos::prelude::window;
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
    /// Whose library is shown.
    pub viewer: Option<ProfileId>,
    /// Where music plays.
    pub output: Option<OutputId>,
    /// The first-start screen was left, maybe without a Spotify account.
    pub welcomed: bool,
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

/// Remembers what is behind a link, so that its page has a title when it is loaded again.
pub fn remember(entry: &Entry) {
    let storage = window().session_storage().ok().flatten();
    if let (Some(storage), Ok(text)) = (storage, serde_json::to_string(entry)) {
        let _ = storage.set_item(&String::from(entry.uri.clone()), &text);
    }
}

pub fn recall(uri: &MediaUri) -> Option<Entry> {
    let storage = window().session_storage().ok().flatten()?;
    let text = storage
        .get_item(&String::from(uri.clone()))
        .ok()
        .flatten()?;
    serde_json::from_str(&text).ok()
}
