//! What somebody searched for, to find it again without typing.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{MediaUri, ProfileId};

const KEPT: usize = 8;
/// In letters. Whatever is longer was pasted by mistake.
const LONGEST: usize = 200;

/// The newest first, for each person.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Searches(BTreeMap<ProfileId, Vec<String>>);

impl Searches {
    /// Those with a word that starts like `typed`, or all of them before anything is typed. Not
    /// the one that is typed already.
    pub fn matching(&self, profile: &ProfileId, typed: &str) -> Vec<&str> {
        let typed = typed.trim().to_lowercase();
        let fits = |text: &&str| {
            let text = text.to_lowercase();
            text != typed && (text.starts_with(&typed) || text.contains(&format!(" {typed}")))
        };
        let known = self.0.get(profile).into_iter().flatten();
        known.map(String::as_str).filter(fits).collect()
    }

    /// Returns whether that changed anything. A link is no search: nobody recognizes it again.
    pub fn remember(&mut self, profile: &ProfileId, text: &str) -> bool {
        let text = text.trim();
        let known = self.0.get(profile);
        let is_newest = known.and_then(|known| known.first()).map(String::as_str) == Some(text);
        let is_too_long = text.chars().count() > LONGEST;
        if text.is_empty() || is_newest || is_too_long || text.parse::<MediaUri>().is_ok() {
            return false;
        }
        self.remove(profile, text);
        let known = self.0.entry(profile.clone()).or_default();
        known.insert(0, text.to_owned());
        known.truncate(KEPT);
        true
    }

    /// Returns whether it was there.
    pub fn remove(&mut self, profile: &ProfileId, text: &str) -> bool {
        let removed = text.to_lowercase();
        let Some(known) = self.0.get_mut(profile) else {
            return false;
        };
        let before = known.len();
        known.retain(|text| text.to_lowercase() != removed);
        known.len() != before
    }

    /// Forgets everything of somebody who is gone. Returns whether there was anything.
    pub fn forget(&mut self, profile: &ProfileId) -> bool {
        self.0.remove(profile).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sam() -> ProfileId {
        "sam".parse().unwrap()
    }

    fn after(texts: &[&str]) -> Searches {
        let mut searches = Searches::default();
        for text in texts {
            searches.remember(&sam(), text);
        }
        searches
    }

    #[test]
    fn the_newest_comes_first_and_only_once() {
        let mut searches = after(&["rain", "Harbour Choir", " RAIN "]);
        assert_eq!(searches.matching(&sam(), ""), ["RAIN", "Harbour Choir"]);
        assert!(!searches.remember(&sam(), "RAIN"), "it is there already");
        assert!(!searches.remember(&sam(), "  "));
        assert!(searches.remove(&sam(), "rain"));
        assert!(!searches.remove(&sam(), "rain"), "it is gone already");
        assert_eq!(searches.matching(&sam(), ""), ["Harbour Choir"]);
    }

    #[test]
    fn only_a_few_are_kept() {
        let texts: Vec<_> = (0..20).map(|number| number.to_string()).collect();
        let texts: Vec<_> = texts.iter().map(String::as_str).collect();
        let searches = after(&texts);
        let kept = searches.matching(&sam(), "");
        assert_eq!((kept.len(), kept[0], kept[KEPT - 1]), (KEPT, "19", "12"));
    }

    #[test]
    fn typing_leaves_those_with_a_word_that_starts_like_it() {
        let searches = after(&["Harbour Choir", "choir music", "Ächoir", "chill"]);
        assert_eq!(
            searches.matching(&sam(), "Cho"),
            ["choir music", "Harbour Choir"]
        );
        assert_eq!(searches.matching(&sam(), "äch"), ["Ächoir"]);
        assert_eq!(searches.matching(&sam(), "CHILL "), [""; 0]);
    }

    #[test]
    fn a_link_is_not_kept() {
        let id = "4uLU6hMCjMI75M1A2tKUQC";
        let link = format!("https://open.spotify.com/track/{id}?si=abc");
        let searches = after(&[&link, &format!("spotify:track:{id}")]);
        assert_eq!(searches, Searches::default());
    }

    #[test]
    fn a_whole_text_is_not_kept() {
        let (longest, longer) = ("ä".repeat(LONGEST), "ä".repeat(LONGEST + 1));
        let searches = after(&[&longest, &longer]);
        assert_eq!(searches.matching(&sam(), ""), [longest]);
    }

    #[test]
    fn everybody_has_their_own() {
        let kids: ProfileId = "kids".parse().unwrap();
        let mut searches = after(&["rain"]);
        assert_eq!(searches.matching(&kids, ""), [""; 0]);
        searches.remember(&kids, "fox");
        let json = serde_json::to_string(&searches).unwrap();
        assert_eq!(json, r#"{"kids":["fox"],"sam":["rain"]}"#);
        assert_eq!(serde_json::from_str::<Searches>(&json).unwrap(), searches);
        assert!(searches.forget(&sam()));
        assert!(!searches.forget(&sam()));
        assert_eq!(searches.matching(&sam(), ""), [""; 0]);
        assert_eq!(searches.matching(&kids, ""), ["fox"]);
    }
}
