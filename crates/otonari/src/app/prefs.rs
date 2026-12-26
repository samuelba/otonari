//! What the window remembers.

use std::path::Path;

use otonari_core::{OutputId, ProfileId, Searches};
use otonari_design::Scheme;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    #[default]
    System,
    Dark,
    Light,
}

impl Appearance {
    pub fn scheme(self, system: Option<Scheme>) -> Scheme {
        match self {
            Self::System => system.unwrap_or_default(),
            Self::Dark => Scheme::Dark,
            Self::Light => Scheme::Light,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[allow(clippy::struct_excessive_bools)] // each is a switch of its own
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
    /// Whether AI agents on this computer get in.
    pub agent: bool,
    pub searches: Searches,
    /// Looks for a newer Otonari every day.
    pub daily_look: bool,
    /// The release nobody wants to hear about.
    pub skipped: Option<String>,
    pub width: f32,
    pub height: f32,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            appearance: Appearance::default(),
            still_bars: false,
            viewer: None,
            output: None,
            welcomed: false,
            agent: false,
            searches: Searches::default(),
            daily_look: true,
            skipped: None,
            width: 1280.0,
            height: 820.0,
        }
    }
}

impl Prefs {
    /// Starts over when the file is missing or damaged: nothing in it is worth an error.
    pub fn load(path: &Path) -> Self {
        let text = std::fs::read(path).ok();
        text.and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) {
        let saved = serde_json::to_vec_pretty(self)
            .map_err(std::io::Error::from)
            .and_then(|text| std::fs::write(path, text));
        if let Err(error) = saved {
            tracing::warn!(%error, "cannot remember the window");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_are_remembered() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("window.json");
        let prefs = Prefs {
            appearance: Appearance::Light,
            still_bars: true,
            output: Some("sonos:RINCON_1".parse().unwrap()),
            ..Prefs::load(&path)
        };
        prefs.save(&path);
        assert_eq!(Prefs::load(&path), prefs);
        std::fs::write(&path, "nonsense").unwrap();
        assert_eq!(Prefs::load(&path), Prefs::default());
    }

    #[test]
    fn the_system_decides_unless_told_otherwise() {
        assert_eq!(
            Appearance::System.scheme(Some(Scheme::Light)),
            Scheme::Light
        );
        assert_eq!(Appearance::System.scheme(None), Scheme::Dark);
        assert_eq!(Appearance::Dark.scheme(Some(Scheme::Light)), Scheme::Dark);
    }
}
