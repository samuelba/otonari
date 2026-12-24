//! Has music play in the chosen room.

use iced::Task;
use otonari_core::client::{PLAYS_AT_MOST, Place, Shelf};
use otonari_core::{Action, Answer, MediaList, MediaUri, PlayMode, ProfileId, Within};

use crate::app::{App, Message};
use crate::link::Link;

impl App {
    pub(in crate::app) fn play(&mut self, media: Vec<MediaUri>, mode: PlayMode) -> Task<Message> {
        match self.place() {
            Some(place) => self.play_in(place, media, None, mode),
            None => self.ask_for_a_room(),
        }
    }

    pub(super) fn play_from(&mut self, shelf: &Shelf, start: usize) -> Task<Message> {
        let Some(place) = self.place() else {
            return self.ask_for_a_room();
        };
        let list = self.shelf(shelf);
        let (media, within) = list.map(|list| list.from(shelf, start)).unwrap_or_default();
        self.play_in(place, media, within, PlayMode::Now)
    }

    pub(super) fn play_in(
        &mut self,
        place: Place,
        mut media: Vec<MediaUri>,
        within: Option<Within>,
        mode: PlayMode,
    ) -> Task<Message> {
        if mode == PlayMode::Now {
            self.wish += 1;
        }
        media.truncate(PLAYS_AT_MOST);
        let Ok(media) = MediaList::try_from(media) else {
            self.say("There is nothing to play here");
            return Task::none();
        };
        let play = Action::Play {
            media,
            profile: place.profile,
            mode,
            within,
        };
        self.execute(place.output, play)
    }

    pub(super) fn play_all(&mut self, shelf: Shelf) -> Task<Message> {
        if let Shelf::Tracks(whole) = shelf {
            return self.play(vec![whole], PlayMode::Now);
        }
        let Some(place) = self.place() else {
            return self.ask_for_a_room();
        };
        let Some(viewer) = self.viewer().cloned() else {
            return Task::none();
        };
        let (known, next) = self.shelves.known(&viewer, &shelf);
        if known.is_empty() && matches!(shelf, Shelf::Station(_)) {
            self.say("Looking for songs…");
        }
        let gathered = gather(self.link.clone(), viewer, shelf, known, next);
        self.wish += 1;
        let wish = self.wish;
        Task::perform(gathered, move |media| {
            Message::Gathered(wish, place.clone(), media)
        })
    }
}

/// `known` and what follows it, until there is enough to play.
pub(super) async fn gather(
    link: Link,
    viewer: ProfileId,
    shelf: Shelf,
    known: Vec<MediaUri>,
    next: Option<u32>,
) -> Result<Vec<MediaUri>, String> {
    let (mut media, mut next) = (known, next);
    while let Some(offset) = next.filter(|_| media.len() < PLAYS_AT_MOST) {
        let answer = link.clone().ask(viewer.clone(), shelf.query(offset)).await;
        match answer {
            Ok(Answer::Tracks(page)) => {
                media.extend(page.items.into_iter().filter_map(|item| item.uri));
                next = page.next;
            }
            // What is known already is better than silence.
            Err(_) if !media.is_empty() => break,
            Err(error) => return Err(error),
            Ok(_) => break,
        }
    }
    Ok(media)
}
