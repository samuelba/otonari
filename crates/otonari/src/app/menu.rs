//! What happens in the menu of a song, an album or a playlist.

use iced::widget::operation;
use iced::{Point, Task};
use otonari_core::client::{
    Choice, Made, Menu, Shelf, Stage, Subject, edit_begun, edit_done, save_done,
};
use otonari_core::{Answer, Edit, Entry, MediaUri, ProfileId, Query};

use super::{App, Message, Page};

pub const NAME: &str = "playlist-name";

/// What is done in an open menu, and what comes back.
#[derive(Debug, Clone)]
pub enum Pick {
    Choose(Choice),
    /// Goes to another part of the menu.
    Go(Stage),
    AddTo(Entry),
    Write(String),
    /// Uses the name that was written.
    Name,
    Delete,
    Close,
    /// Whether the viewer has saved what the menu is about.
    Known(MediaUri, Result<Answer, String>),
    /// With the sentence to say when it worked.
    Edited(ProfileId, Edit, String, Result<MediaUri, String>),
}

impl App {
    pub(super) fn offer(&mut self, subject: Subject, at: Point) -> Task<Message> {
        let Some(viewer) = self.viewer().cloned() else {
            return Task::none();
        };
        let menu = Menu::new(subject);
        let uri = menu.subject.uri.clone();
        let asks = menu.can_be_saved();
        self.menu = Some((menu, at));
        // What is typed next is not for a field below the menu.
        let leave_field = operation::focus(NAME);
        if !asks {
            return leave_field;
        }
        let media = vec![uri.clone()];
        let answer = self.link.clone().ask(viewer, Query::AreSaved { media });
        let known = Task::perform(answer, move |answer| {
            Message::Menu(Pick::Known(uri.clone(), answer))
        });
        Task::batch([leave_field, known])
    }

    pub(super) fn pick(&mut self, pick: Pick) -> Task<Message> {
        match pick {
            Pick::Edited(profile, edit, done, answer) => {
                return self.edited(&profile, &edit, done, answer);
            }
            Pick::Close => self.menu = None,
            Pick::Choose(choice) => return self.chosen(choice),
            pick => {
                let Some((menu, _)) = &mut self.menu else {
                    return Task::none();
                };
                match pick {
                    Pick::Known(uri, answer) => menu.know(&uri, &answer),
                    Pick::Write(text) => menu.write(text),
                    Pick::Go(stage) => return self.show(stage),
                    Pick::AddTo(playlist) => {
                        let edit = menu.add_to(&playlist.uri);
                        return self.edit(edit, &playlist.title);
                    }
                    Pick::Name => {
                        if let Some(edit) = menu.named() {
                            return self.edit(edit, "");
                        }
                    }
                    Pick::Delete => {
                        let playlist = menu.subject.uri.clone();
                        self.menu = None;
                        return self.delete(playlist);
                    }
                    _ => {}
                }
            }
        }
        Task::none()
    }

    fn chosen(&mut self, choice: Choice) -> Task<Message> {
        let Some((menu, _)) = &self.menu else {
            return Task::none();
        };
        let subject = menu.subject.clone();
        match choice {
            Choice::AddTo => return self.show(Stage::Playlists),
            Choice::Rename => return self.show(Stage::OtherName(subject.title)),
            Choice::Delete => return self.show(Stage::Delete),
            Choice::CopyIt => {
                let edit = menu.copy_it();
                return match edit {
                    Some(edit) => self.edit(edit, ""),
                    None => self.show(Stage::NewName(String::new())),
                };
            }
            _ => self.menu = None,
        }
        match choice {
            Choice::Play(mode) => self.play(vec![subject.uri], mode),
            Choice::Station => {
                let Subject {
                    uri,
                    title,
                    subtitle,
                    art_url,
                    ..
                } = subject;
                let station = Made::station(uri, title, subtitle, art_url);
                self.go(Page::Made(station))
            }
            Choice::Save | Choice::Unsave => {
                let is_saved = choice == Choice::Save;
                self.say(save_done(&subject.uri, is_saved));
                self.save(subject.uri, is_saved)
            }
            Choice::TakeOut => match subject.within {
                Some(shelf) => self.take_out(&shelf, &subject.uri),
                None => Task::none(),
            },
            Choice::Share => {
                self.say("Copied");
                iced::clipboard::write(subject.uri.link())
            }
            _ => Task::none(),
        }
    }

    fn show(&mut self, stage: Stage) -> Task<Message> {
        let Some((menu, _)) = &mut self.menu else {
            return Task::none();
        };
        menu.stage = stage;
        match menu.stage {
            Stage::Playlists => {
                let open = self.open_shelves();
                Task::batch([open, self.load_more(Shelf::Playlists)])
            }
            Stage::NewName(_) | Stage::OtherName(_) => {
                Task::batch([operation::focus(NAME), operation::select_all(NAME)])
            }
            _ => Task::none(),
        }
    }

    pub(super) fn chooses_playlist(&self) -> bool {
        let menu = self.menu.as_ref();
        menu.is_some_and(|(menu, _)| menu.stage == Stage::Playlists)
    }

    /// Loads all playlists while one of them is chosen: own ones may be at the end.
    pub(super) fn load_targets(&mut self) -> Task<Message> {
        let list = self.shelf(&Shelf::Playlists);
        let has_failed = list.is_some_and(|list| list.error.is_some());
        if self.chooses_playlist() && !has_failed {
            self.load_more(Shelf::Playlists)
        } else {
            Task::none()
        }
    }

    /// Makes a playlist out of a mix.
    pub(super) fn keep(&mut self, made: &Made) -> Task<Message> {
        match self.shelf(&made.shelf).and_then(|list| made.keep(list)) {
            Some(edit) if self.keeping.is_none() => {
                self.keeping = Some(edit.clone());
                self.edit(edit, "")
            }
            _ => Task::none(),
        }
    }

    fn edit(&mut self, edit: Edit, playlist: &str) -> Task<Message> {
        self.menu = None;
        let Some(viewer) = self.viewer().cloned() else {
            return Task::none();
        };
        self.say(edit_begun(&edit));
        let done = edit_done(&edit, playlist);
        let answer = self.link.clone().edit(viewer.clone(), edit.clone());
        Task::perform(answer, move |answer| {
            let (viewer, edit, done) = (viewer.clone(), edit.clone(), done.clone());
            Message::Menu(Pick::Edited(viewer, edit, done, answer))
        })
    }

    fn edited(
        &mut self,
        profile: &ProfileId,
        edit: &Edit,
        done: String,
        answer: Result<MediaUri, String>,
    ) -> Task<Message> {
        let is_done = answer.is_ok();
        self.keeping.take_if(|kept| kept == edit);
        self.say(answer.map_or_else(|error| error, |_| done));
        if let Edit::Rename { playlist, name } = edit {
            if !is_done {
                return Task::none();
            }
            let pages = self.history.iter_mut().chain([&mut self.page]);
            for page in pages {
                if let Page::Open(entry) = page
                    && entry.uri == *playlist
                {
                    name.as_str().clone_into(&mut entry.title);
                }
            }
        }
        // Something may have been added despite an error.
        self.shelves.edited(profile, edit);
        self.open_shelves()
    }

    fn delete(&mut self, playlist: MediaUri) -> Task<Message> {
        let shows_it = |page: &Page| matches!(page, Page::Open(entry) if entry.uri == playlist);
        self.history.retain(|page| !shows_it(page));
        let back = if shows_it(&self.page) {
            self.back()
        } else {
            Task::none()
        };
        self.say("Deleted the playlist");
        Task::batch([back, self.save(playlist, false)])
    }
}

#[cfg(test)]
mod tests;
