//! What happens in the menu of a song, an album or a playlist.

use leptos::prelude::*;
use leptos::task::spawn_local;
use otonari_core::api::{EditPlaylists, Edited};
use otonari_core::client::{Choice, Made, Menu, Stage, Subject, edit_begun, edit_done, save_done};
use otonari_core::{Edit, Entry, ProfileId, Query};

use super::App;
use crate::widget::path;
use crate::{api, prefs};

impl App {
    /// Opens a menu at that place of the window. Without somebody who listens there is none.
    pub fn offer(self, subject: Subject, at: (i32, i32)) -> bool {
        let Some(viewer) = self.viewer.get_untracked() else {
            return false;
        };
        let menu = Menu::new(subject);
        let uri = menu.subject.uri.clone();
        let asks = menu.can_be_saved();
        self.menu_at.set(at);
        self.menu.set(Some(menu));
        if asks {
            spawn_local(async move {
                let media = vec![uri.clone()];
                let answer = self.ask(viewer, Query::AreSaved { media }).await;
                self.menu.update(|menu| {
                    if let Some(menu) = menu {
                        menu.know(&uri, &answer);
                    }
                });
            });
        }
        true
    }

    pub fn choose_in_menu(self, choice: Choice) {
        let Some(menu) = self.menu.get_untracked() else {
            return;
        };
        let subject = &menu.subject;
        match choice {
            Choice::AddTo => return self.show_in_menu(Stage::Playlists),
            Choice::Rename => return self.show_in_menu(Stage::OtherName(subject.title.clone())),
            Choice::Delete => return self.show_in_menu(Stage::Delete),
            Choice::CopyIt => {
                return match menu.copy_it() {
                    Some(edit) => self.edit(edit, ""),
                    None => self.show_in_menu(Stage::NewName(String::new())),
                };
            }
            _ => self.menu.set(None),
        }
        let uri = subject.uri.clone();
        match choice {
            Choice::Play(mode) => self.play(vec![uri], mode),
            Choice::Station => {
                self.remember(&Entry {
                    uri: uri.clone(),
                    title: subject.title.clone(),
                    subtitle: subject.subtitle.clone(),
                    art_url: subject.art_url.clone(),
                    can_change: false,
                    is_own: None,
                });
                self.go(&format!("/station{}", path(&uri)));
            }
            Choice::Save | Choice::Unsave => {
                let is_saved = choice == Choice::Save;
                self.say(save_done(&uri, is_saved));
                self.save(uri, is_saved);
            }
            Choice::TakeOut => {
                if let Some(shelf) = subject.within.clone() {
                    self.take_out(shelf, &uri);
                }
            }
            Choice::Share => self.copy(uri.link()),
            _ => {}
        }
    }

    pub fn show_in_menu(self, stage: Stage) {
        self.menu.update(|menu| {
            if let Some(menu) = menu {
                menu.stage = stage;
            }
        });
    }

    pub fn add_to_playlist(self, playlist: &Entry) {
        let edit = self
            .menu
            .with_untracked(|menu| Some(menu.as_ref()?.add_to(&playlist.uri)));
        if let Some(edit) = edit {
            self.edit(edit, &playlist.title);
        }
    }

    /// Uses the name that was written in the menu.
    pub fn use_name(self) {
        let edit = self
            .menu
            .with_untracked(|menu| menu.as_ref().and_then(Menu::named));
        if let Some(edit) = edit {
            self.edit(edit, "");
        }
    }

    pub fn delete_playlist(self) {
        let Some(menu) = self.menu.get_untracked() else {
            return;
        };
        self.menu.set(None);
        let playlist = menu.subject.uri;
        let is_shown = window().location().pathname().ok() == Some(path(&playlist));
        if is_shown {
            self.go("/library/playlists");
        }
        self.say("Deleted the playlist");
        self.save(playlist, false);
    }

    /// Makes a playlist out of a mix.
    pub fn keep(self, made: &Made) {
        if self.keeping.with_untracked(Option::is_some) {
            return;
        }
        let edit = self.shelves.with_untracked(|shelves| {
            let list = shelves.get(self.viewer.get_untracked().as_ref(), &made.shelf)?;
            made.keep(list)
        });
        if let Some(edit) = edit {
            self.keeping.set(Some(edit.clone()));
            self.edit(edit, "");
        }
    }

    fn edit(self, edit: Edit, playlist: &str) {
        self.menu.set(None);
        let Some(profile) = self.viewer.get_untracked() else {
            return;
        };
        self.say(edit_begun(&edit));
        let done = edit_done(&edit, playlist);
        spawn_local(async move {
            let ask = EditPlaylists {
                profile: profile.clone(),
                edit,
            };
            let answer = api::post::<Edited>("/api/edit-playlists", &ask).await;
            let answer = self.noted(answer);
            if self
                .keeping
                .with_untracked(|kept| kept.as_ref() == Some(&ask.edit))
            {
                self.keeping.set(None);
            }
            self.edited(&profile, &ask.edit, answer.is_ok());
            self.say(answer.map_or_else(|error| error, |_| done));
        });
    }

    fn edited(self, profile: &ProfileId, edit: &Edit, is_done: bool) {
        if let Edit::Rename { playlist, name } = edit {
            if !is_done {
                return;
            }
            let people = self
                .state
                .with_untracked(|state| state.profiles().keys().cloned().collect::<Vec<_>>());
            for person in people {
                if let Some(entry) = prefs::recall(&person, playlist) {
                    let title = name.as_str().to_owned();
                    prefs::remember(&person, &Entry { title, ..entry });
                }
            }
        }
        // Something may have been added despite an error.
        self.shelves.update(|shelves| shelves.edited(profile, edit));
        self.library_changes.update(|count| *count += 1);
    }

    pub fn copy(self, text: String) {
        spawn_local(async move {
            self.say(if api::copy(&text).await {
                "Copied"
            } else {
                "The browser cannot copy here"
            });
        });
    }
}
