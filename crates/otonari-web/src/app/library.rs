//! What Spotify knows: lists, searches, the queue and what is saved.

use std::num::NonZeroU32;

use leptos::prelude::*;
use leptos::task::spawn_local;
use otonari_core::api::{Ask, ChangePlaylist, KeepSearch, PlaylistVersion, Save};
use otonari_core::client::{Shelf, Shelves};
use otonari_core::{
    Action, Answer, Entry, MediaKind, MediaUri, OutputId, PlaylistChange, ProfileId, Query, Queue,
};

use super::App;
use crate::{api, prefs};

const TYPING: std::time::Duration = std::time::Duration::from_millis(300);

impl App {
    pub(super) async fn ask(self, profile: ProfileId, query: Query) -> Result<Answer, String> {
        self.noted(api::post("/api/ask", &Ask { profile, query }).await)
    }

    /// Keeps the title of `entry` for its page.
    pub fn remember(self, entry: &Entry) {
        if let Some(viewer) = self.viewer.get_untracked() {
            prefs::remember(&viewer, entry);
        }
    }

    pub fn recall(self, uri: &MediaUri) -> Option<Entry> {
        self.source.track();
        prefs::recall(&self.viewer.get()?, uri)
    }

    /// Finds out the name of `media` and whose it is, unless this browser remembers it. In an
    /// effect, again for each person and login.
    pub fn look_up_name(self, media: MediaUri) {
        self.source.track();
        let viewer = self.viewer.get();
        let is_unknown = |viewer: &ProfileId| prefs::recall(viewer, &media).is_none();
        let Some(viewer) = viewer.filter(is_unknown) else {
            return;
        };
        spawn_local(async move {
            let text = String::from(media);
            let answer = self
                .ask(viewer.clone(), Query::Search { text, offset: 0 })
                .await;
            // The page works without a name.
            let Ok(Answer::Found(found)) = answer else {
                return;
            };
            let songs = found.tracks.into_iter().filter_map(|song| {
                Some(Entry {
                    uri: song.uri?,
                    title: song.title,
                    subtitle: song.artist,
                    art_url: song.art_url,
                    can_change: false,
                    is_own: None,
                })
            });
            let entries = [found.albums, found.artists, found.playlists];
            for entry in entries.into_iter().flatten().chain(songs) {
                prefs::remember(&viewer, &entry);
            }
            self.names_found.update(|count| *count += 1);
        });
    }

    /// Loads `shelf` unless it was just loaded. In an effect, again after each login and whenever a
    /// library changed.
    pub fn open(self, shelf: Shelf) {
        self.source.track();
        self.library_changes.track();
        let Some(viewer) = self.viewer.get() else {
            return;
        };
        let now = self.now_ms();
        let is_missing = self
            .shelves
            .try_update(|shelves| shelves.open(&viewer, &shelf, now));
        if is_missing == Some(true) {
            self.load(viewer, shelf, 0);
        }
    }

    pub fn more(self, shelf: Shelf) {
        let Some(viewer) = self.viewer.get_untracked() else {
            return;
        };
        let next = self
            .shelves
            .try_update(|shelves| shelves.more(&viewer, &shelf));
        if let Some(offset) = next.flatten() {
            self.load(viewer, shelf, offset);
        }
    }

    fn load(self, viewer: ProfileId, shelf: Shelf, offset: u32) {
        spawn_local(async move {
            let answer = self.ask(viewer.clone(), shelf.query(offset)).await;
            let now = self.now_ms();
            let is_stale = self
                .shelves
                .try_update(|shelves| shelves.loaded(&viewer, &shelf, offset, answer, now));
            if is_stale == Some(true) {
                self.open(shelf);
            }
        });
    }

    /// Puts a track of a playlist in front of another one.
    pub fn rearrange(self, shelf: Shelf, from: usize, before: usize) {
        self.change(shelf, |shelves, profile, shelf| {
            shelves.rearrange(profile, shelf, from, before)
        });
    }

    pub fn take_out(self, shelf: Shelf, track: &MediaUri) {
        self.change(shelf, |shelves, profile, shelf| {
            shelves.remove(profile, shelf, track)
        });
    }

    fn change(
        self,
        shelf: Shelf,
        change: impl FnOnce(&mut Shelves, &ProfileId, &Shelf) -> Option<PlaylistChange>,
    ) {
        let Some(profile) = self.viewer.get_untracked() else {
            return;
        };
        let change = self
            .shelves
            .try_update(|shelves| change(shelves, &profile, &shelf));
        let mut next = change.flatten();
        spawn_local(async move {
            while let Some(change) = next.take() {
                let ask = ChangePlaylist {
                    profile: profile.clone(),
                    change,
                };
                let answer = api::post::<PlaylistVersion>("/api/change-playlist", &ask).await;
                let (version, error) = match self.noted(answer) {
                    Ok(PlaylistVersion { version }) => (Some(version), None),
                    Err(error) => (None, Some(error)),
                };
                let after = self
                    .shelves
                    .try_update(|shelves| shelves.changed(&profile, &shelf, version));
                next = after.flatten();
                if let Some(error) = error {
                    self.say(error);
                }
                // It has to be loaded again after an error, and if something was added meanwhile.
                self.open(shelf.clone());
            }
        });
    }

    pub fn type_search(self, text: String) {
        let is_empty = text.trim().is_empty();
        self.search.update(|search| {
            search.generation += 1;
            search.text = text;
            search.error = None;
            search.loading = !is_empty;
            if is_empty {
                search.results = None;
            }
        });
        let generation = self.search.with_untracked(|search| search.generation);
        let look = move || {
            if self.search.with_untracked(|search| search.generation) == generation {
                self.look_up();
            }
        };
        if !is_empty {
            set_timeout(look, TYPING);
        }
    }

    /// Searches for `text` once more.
    pub fn search_again(self, text: String) {
        self.search.update(|search| search.text = text);
        self.look_up();
    }

    /// Remembers what is typed. Not while somebody still types: that would keep every beginning.
    pub fn keep_search(self) {
        let Some(viewer) = self.viewer.get_untracked() else {
            return;
        };
        let text = self.search.with_untracked(|search| search.text.clone());
        let mut searches = self.state.with_untracked(|state| state.searches().clone());
        if searches.remember(&viewer, &text) {
            self.change_searches(viewer, text, true);
        }
    }

    pub fn forget_search(self, text: String) {
        if let Some(viewer) = self.viewer.get_untracked() {
            self.change_searches(viewer, text, false);
        }
    }

    /// The server tells every device about it, also this one.
    fn change_searches(self, profile: ProfileId, text: String, kept: bool) {
        let search = KeepSearch {
            profile,
            text,
            kept,
        };
        spawn_local(async move {
            let done = api::tell("/api/searches", &search).await;
            if let Err(error) = self.noted(done) {
                self.say(error);
            }
        });
    }

    pub(super) fn look_up(self) {
        let text = self
            .search
            .with_untracked(|search| search.text.trim().to_owned());
        let viewer = self.viewer.get_untracked().filter(|_| !text.is_empty());
        let Some(viewer) = viewer else {
            return self.search.update(|search| search.loading = false);
        };
        self.search.update(|search| {
            search.generation += 1;
            search.loading = true;
            search.error = None;
        });
        let generation = self.search.with_untracked(|search| search.generation);
        spawn_local(async move {
            let query = Query::Search { text, offset: 0 };
            let answer = self.ask(viewer, query).await;
            self.search.update(|search| {
                if search.generation != generation {
                    return;
                }
                search.loading = false;
                match answer {
                    Ok(Answer::Found(results)) => search.results = Some(results),
                    Ok(_) => {}
                    Err(error) => search.error = Some(error),
                }
            });
        });
    }

    /// What plays in the player's room.
    pub fn playing(self) -> Option<MediaUri> {
        self.item.with(|item| item.as_ref()?.uri.clone())
    }

    /// Loads the queue of the player's room again whenever it changes. For views that show it.
    pub fn follow_queue(self) {
        let room = Memo::new(move |_| {
            self.leader
                .with(|room| room.as_ref().map(|room| room.id.clone()))
        });
        let playing = Memo::new(move |_| self.playing());
        Effect::new(move |_| {
            self.queue_changes.track();
            // Only tracking it would leave it without a value to compare the next one with.
            playing.get();
            self.load_queue(room.get());
        });
    }

    fn load_queue(self, room: Option<OutputId>) {
        let Some(output @ (OutputId::Sonos(_) | OutputId::Local)) = room else {
            return;
        };
        self.queue_asked.update_value(|asked| *asked += 1);
        let asked = self.queue_asked.get_value();
        spawn_local(async move {
            let path = format!("/api/queue?output={}", api::encode(&output.to_string()));
            let queue = self.noted(api::get::<Queue>(&path).await);
            let is_shown = self.queue_asked.get_value() == asked
                && self
                    .leader
                    .with_untracked(|room| room.as_ref().is_some_and(|room| room.id == output));
            let has_one = self
                .queue
                .with_untracked(|shown| matches!(shown, Some((room, Ok(_))) if *room == output));
            match queue {
                _ if !is_shown => {}
                Err(error) if has_one => self.say(error),
                queue => self.queue.set(Some((output, queue))),
            }
        });
    }

    /// Puts a row of the queue in front of another one.
    pub fn move_in_queue(self, from: usize, before: usize) {
        let place = |row: usize| NonZeroU32::new(u32::try_from(row).ok()?.checked_add(1)?);
        let Some((position, before)) = place(from).zip(place(before)) else {
            return;
        };
        let moved = self.queue.with_untracked(|shown| {
            let (room, Ok(queue)) = shown.as_ref()? else {
                return None;
            };
            let after = queue
                .can_rearrange()
                .then(|| queue.rearranged(position, before));
            Some((room.clone(), queue.version, after.flatten()?))
        });
        let Some((room, version, after)) = moved else {
            return;
        };
        // An answer that is on its way still has the old order.
        self.queue_asked.update_value(|asked| *asked += 1);
        self.queue.set(Some((room.clone(), Ok(after))));
        let action = Action::MoveInQueue {
            position,
            before,
            version,
        };
        self.execute(room, action);
    }

    pub fn load_queue_again(self) {
        self.queue_changes.update(|count| *count += 1);
    }

    /// Whether the viewer has saved what plays. `None` while that is not known.
    pub fn heart(self) -> Option<(MediaUri, bool)> {
        let (viewer, playing) = (self.viewer.get()?, self.playing()?);
        self.heart.with(|heart| {
            let (who, uri, saved) = heart.as_ref()?;
            (*who == viewer && *uri == playing).then(|| (uri.clone(), *saved))
        })
    }

    pub(super) fn ask_heart(self, source: Option<(ProfileId, u64)>, playing: Option<MediaUri>) {
        self.heart.set(None);
        let track = playing.filter(|uri| uri.kind() == MediaKind::Track);
        let Some(((viewer, _), uri)) = source.zip(track) else {
            return;
        };
        spawn_local(async move {
            let media = vec![uri.clone()];
            let answer = self.ask(viewer.clone(), Query::AreSaved { media }).await;
            if let Ok(Answer::Saved(saved)) = answer
                && let Some(saved) = saved.first()
                && self.is_shown(&viewer, &uri)
            {
                self.heart.set(Some((viewer, uri, *saved)));
            }
        });
    }

    /// Whether the heart is still about this person and track.
    fn is_shown(self, viewer: &ProfileId, uri: &MediaUri) -> bool {
        let is_viewer = self
            .viewer
            .with_untracked(|shown| shown.as_ref() == Some(viewer));
        is_viewer
            && self.item.with_untracked(|item| {
                item.as_ref().and_then(|item| item.uri.as_ref()) == Some(uri)
            })
    }

    pub fn save(self, uri: MediaUri, saved: bool) {
        let Some(profile) = self.viewer.get_untracked() else {
            return;
        };
        if self.is_shown(&profile, &uri) {
            self.heart.set(Some((profile.clone(), uri.clone(), saved)));
        }
        self.shelves
            .update(|shelves| shelves.saved(&profile, &uri, saved));
        self.library_changes.update(|count| *count += 1);
        spawn_local(async move {
            let save = Save {
                profile: profile.clone(),
                media: vec![uri.clone()],
                saved,
            };
            let done = api::tell("/api/save", &save).await;
            if let Err(error) = self.noted(done) {
                self.say(error);
                // The list shows what did not happen.
                self.shelves
                    .update(|shelves| shelves.saved(&profile, &uri, true));
                self.library_changes.update(|count| *count += 1);
                if self.is_shown(&profile, &uri) {
                    self.heart.set(Some((profile, uri, !saved)));
                }
            }
        });
    }
}
