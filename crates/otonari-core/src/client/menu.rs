//! What can be done with a song, an album, a playlist or an artist besides opening it.

use super::Shelf;
use crate::{Answer, Edit, Entry, Item, MediaKind, MediaList, MediaUri, PlayMode, PlaylistName};

/// What a menu is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subject {
    pub uri: MediaUri,
    pub title: String,
    pub subtitle: String,
    pub art_url: Option<String>,
    /// The list it can be taken out of.
    pub within: Option<Shelf>,
    /// Whether it is a playlist of the viewer. `None` for everything else, and while nobody knows.
    pub is_own: Option<bool>,
}

impl Subject {
    /// `None` for what Spotify does not know.
    pub fn track(item: &Item, within: Option<Shelf>) -> Option<Self> {
        Some(Self {
            uri: item.uri.clone()?,
            title: item.title.clone(),
            subtitle: item.artist.clone(),
            art_url: item.art_url.clone(),
            within,
            is_own: None,
        })
    }

    pub fn entry(entry: &Entry) -> Self {
        Self {
            uri: entry.uri.clone(),
            title: entry.title.clone(),
            subtitle: entry.subtitle.clone(),
            art_url: entry.art_url.clone(),
            within: None,
            is_own: entry.is_own,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Play(PlayMode),
    Save,
    Unsave,
    /// Shows songs that go with it.
    Station,
    /// Chooses a playlist to add it to.
    AddTo,
    /// Makes a playlist with the same songs.
    CopyIt,
    Rename,
    TakeOut,
    Delete,
    Share,
}

impl Choice {
    pub const fn label(self, kind: MediaKind) -> &'static str {
        match (self, kind) {
            (Self::Play(PlayMode::Now), _) => "Play now",
            (Self::Play(PlayMode::Next), _) => "Play next",
            (Self::Play(PlayMode::Last), _) => "Add to the queue",
            (Self::Save, MediaKind::Track) => "Add to liked songs",
            (Self::Save, MediaKind::Album) => "Save as an album",
            (Self::Save, MediaKind::Artist) => "Follow",
            (Self::Save, _) => "Save to your library",
            (Self::Unsave, MediaKind::Track) => "Remove from liked songs",
            (Self::Unsave, MediaKind::Artist) => "Unfollow",
            (Self::Unsave, _) => "Remove from your library",
            (Self::Station, _) => "Show its station",
            (Self::AddTo, MediaKind::Track | MediaKind::Episode) => "Add to a playlist…",
            (Self::AddTo, _) => "Add its songs to a playlist…",
            (Self::CopyIt, MediaKind::Playlist) => "Save a copy",
            (Self::CopyIt, _) => "Save as a playlist",
            (Self::Rename, _) => "Rename…",
            (Self::TakeOut, _) => "Remove from this playlist",
            (Self::Delete, _) => "Delete this playlist…",
            (Self::Share, _) => "Copy the link",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stage {
    Choices,
    /// Which playlist to add it to.
    Playlists,
    /// The name of a new playlist that it goes into.
    NewName(String),
    /// Another name for it.
    OtherName(String),
    /// Whether to delete it.
    Delete,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Menu {
    pub subject: Subject,
    pub stage: Stage,
    /// Whether it is in the viewer's library. `None` while that is not known.
    saved: Option<bool>,
}

impl Menu {
    pub const fn new(subject: Subject) -> Self {
        Self {
            subject,
            stage: Stage::Choices,
            saved: None,
        }
    }

    /// Whether the library has to be asked for it.
    pub const fn can_be_saved(&self) -> bool {
        match self.subject.uri.kind() {
            MediaKind::Track | MediaKind::Album | MediaKind::Artist => true,
            // Own ones are always in it, and taking them out deletes them.
            MediaKind::Playlist => matches!(self.subject.is_own, Some(false)),
            _ => false,
        }
    }

    /// Takes the answer to whether `media` is saved.
    pub fn know(&mut self, media: &MediaUri, answer: &Result<Answer, String>) {
        if *media == self.subject.uri {
            // Adding it once more does no harm.
            self.saved =
                Some(matches!(answer, Ok(Answer::Saved(saved)) if saved.first() == Some(&true)));
        }
    }

    /// In the order to show them, and whether each one can be chosen already.
    pub fn choices(&self) -> Vec<(Choice, bool)> {
        let kind = self.subject.uri.kind();
        let is_list = matches!(kind, MediaKind::Album | MediaKind::Playlist);
        let is_song = matches!(kind, MediaKind::Track | MediaKind::Episode);
        let is_own = self.subject.is_own == Some(true);
        let mut choices = Vec::new();
        if is_list || is_song {
            let modes = [PlayMode::Now, PlayMode::Next, PlayMode::Last];
            choices.extend(modes.map(|mode| (Choice::Play(mode), true)));
        }
        if self.can_be_saved() {
            let choice = match self.saved {
                Some(true) => Choice::Unsave,
                _ => Choice::Save,
            };
            choices.push((choice, self.saved.is_some()));
        }
        let has_station = matches!(kind, MediaKind::Track | MediaKind::Artist);
        let more = [
            (Choice::Station, has_station),
            (Choice::CopyIt, is_list),
            (Choice::AddTo, is_list || is_song),
            (Choice::TakeOut, self.subject.within.is_some()),
            (Choice::Rename, is_own),
            (Choice::Delete, is_own),
            (Choice::Share, true),
        ];
        choices.extend(more.into_iter().filter(|(_, is_offered)| *is_offered));
        choices
    }

    /// The playlists it can be added to.
    pub fn targets<'a>(&self, playlists: &'a [Entry]) -> impl Iterator<Item = &'a Entry> {
        let own = self.subject.uri.clone();
        let playlists = playlists.iter();
        playlists.filter(move |playlist| playlist.can_change && playlist.uri != own)
    }

    pub fn add_to(&self, playlist: &MediaUri) -> Edit {
        Edit::Add {
            playlist: playlist.clone(),
            media: MediaList::one(self.subject.uri.clone()),
        }
    }

    /// Makes a playlist with the same name and songs.
    pub fn copy_it(&self) -> Option<Edit> {
        Some(Edit::Create {
            name: PlaylistName::from_title(&self.subject.title)?,
            media: MediaList::one(self.subject.uri.clone()),
        })
    }

    /// What the entered name is for. `None` while it cannot be one.
    pub fn named(&self) -> Option<Edit> {
        match &self.stage {
            Stage::NewName(name) => Some(Edit::Create {
                name: name.parse().ok()?,
                media: MediaList::one(self.subject.uri.clone()),
            }),
            Stage::OtherName(name) => Some(Edit::Rename {
                playlist: self.subject.uri.clone(),
                name: name.parse().ok()?,
            }),
            _ => None,
        }
    }

    /// Takes what was typed.
    pub fn write(&mut self, text: String) {
        if let Stage::NewName(name) | Stage::OtherName(name) = &mut self.stage {
            *name = text;
        }
    }
}

/// What to say while `edit` goes on: a long list takes a while.
pub const fn edit_begun(edit: &Edit) -> &'static str {
    match edit {
        Edit::Create { .. } => "Making the playlist…",
        Edit::Rename { .. } => "Renaming…",
        Edit::Add { .. } => "Adding…",
    }
}

/// What to say once `edit` is done. `playlist` is what the playlist was called before.
pub fn edit_done(edit: &Edit, playlist: &str) -> String {
    match edit {
        Edit::Create { name, .. } => format!("Made the playlist “{}”", name.as_str()),
        Edit::Rename { name, .. } => format!("It is called “{}” now", name.as_str()),
        Edit::Add { .. } => format!("Added to “{playlist}”"),
    }
}

/// What to say once `media` is in the library or out of it.
pub const fn save_done(media: &MediaUri, saved: bool) -> &'static str {
    match (media.kind(), saved) {
        (MediaKind::Track, true) => "Added to liked songs",
        (MediaKind::Track, false) => "Removed from liked songs",
        (MediaKind::Artist, true) => "You follow this artist now",
        (MediaKind::Artist, false) => "You no longer follow this artist",
        (_, true) => "Saved to your library",
        (_, false) => "Removed from your library",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(kind: &str, can_change: bool) -> Entry {
        Entry {
            uri: format!("spotify:{kind}:4uLU6hMCjMI75M1A2tKUQC")
                .parse()
                .unwrap(),
            title: "Rain".into(),
            subtitle: "Sam".into(),
            art_url: None,
            can_change,
            is_own: (kind == "playlist").then_some(can_change),
        }
    }

    fn menu(kind: &str, can_change: bool) -> Menu {
        Menu::new(Subject::entry(&entry(kind, can_change)))
    }

    fn labels(menu: &Menu) -> Vec<&'static str> {
        let kind = menu.subject.uri.kind();
        let choices = menu.choices().into_iter().skip(3);
        choices.map(|(choice, _)| choice.label(kind)).collect()
    }

    #[test]
    fn an_album_can_be_saved_as_an_album_and_as_a_playlist() {
        let labels = labels(&menu("album", false));
        let expected = [
            "Save as an album",
            "Save as a playlist",
            "Add its songs to a playlist…",
            "Copy the link",
        ];
        assert_eq!(labels, expected);
    }

    #[test]
    fn only_own_playlists_can_be_renamed_and_deleted() {
        let own = labels(&menu("playlist", true));
        assert!(own.contains(&"Rename…") && own.contains(&"Delete this playlist…"));
        assert!(!own.contains(&"Save to your library"));
        let foreign = labels(&menu("playlist", false));
        assert!(!foreign.contains(&"Rename…") && !foreign.contains(&"Delete this playlist…"));
        assert!(foreign.contains(&"Save to your library"));
    }

    #[test]
    fn a_playlist_of_nobody_knows_whom_is_not_taken_away() {
        let mut shared = entry("playlist", true);
        for (is_own, expected) in [(None, false), (Some(false), true)] {
            shared.is_own = is_own;
            let labels = labels(&Menu::new(Subject::entry(&shared)));
            assert_eq!(labels.contains(&"Save to your library"), expected);
            assert!(!labels.contains(&"Rename…") && !labels.contains(&"Delete this playlist…"));
        }
    }

    #[test]
    fn an_artist_can_be_followed_and_has_a_station_and_a_link() {
        let mut menu = menu("artist", false);
        let uri = menu.subject.uri.clone();
        let rest = [(Choice::Station, true), (Choice::Share, true)];
        for (saved, choice, label) in [
            (false, Choice::Save, "Follow"),
            (true, Choice::Unsave, "Unfollow"),
        ] {
            menu.know(&uri, &Ok(Answer::Saved(vec![saved])));
            let choices = menu.choices();
            assert_eq!(choices[0], (choice, true));
            assert_eq!(choice.label(MediaKind::Artist), label);
            assert_eq!(choices[1..], rest);
        }
    }

    #[test]
    fn a_song_leaves_only_a_list_that_may_be_changed() {
        let mut menu = menu("track", false);
        let has = |menu: &Menu| menu.choices().contains(&(Choice::TakeOut, true));
        assert!(!has(&menu));
        menu.subject.within = Some(Shelf::of(&entry("playlist", true).uri));
        assert!(has(&menu));
    }

    #[test]
    fn nothing_is_saved_or_removed_before_the_library_answers() {
        let mut menu = menu("album", false);
        let uri = menu.subject.uri.clone();
        assert_eq!(menu.choices()[3], (Choice::Save, false));
        menu.know(&entry("track", false).uri, &Ok(Answer::Saved(vec![true])));
        assert_eq!(menu.choices()[3], (Choice::Save, false), "another one");
        menu.know(&uri, &Ok(Answer::Saved(vec![true])));
        assert_eq!(menu.choices()[3], (Choice::Unsave, true));
        menu.know(&uri, &Err("offline".into()));
        assert_eq!(menu.choices()[3], (Choice::Save, true));
    }

    #[test]
    fn a_playlist_is_not_added_to_itself() {
        let menu = menu("playlist", true);
        let mut other = entry("playlist", true);
        other.uri = "spotify:playlist:0000000000000000000001".parse().unwrap();
        let foreign = Entry {
            can_change: false,
            uri: "spotify:playlist:0000000000000000000002".parse().unwrap(),
            ..other.clone()
        };
        let all = [entry("playlist", true), other.clone(), foreign];
        assert!(menu.targets(&all).eq([&other]));
    }

    #[test]
    fn a_name_is_needed_first() {
        let mut menu = menu("playlist", true);
        assert_eq!(menu.named(), None);
        menu.write("ignored".into());
        assert_eq!(menu.stage, Stage::Choices);
        menu.stage = Stage::OtherName(String::new());
        assert_eq!(menu.named(), None);
        menu.write(" Snow ".into());
        let edit = menu.named().unwrap();
        assert_eq!(edit_done(&edit, "Rain"), "It is called “Snow” now");
        menu.stage = Stage::NewName("Snow".into());
        assert!(
            matches!(menu.named(), Some(Edit::Create { media, .. }) if media.as_slice().len() == 1)
        );
    }
}
