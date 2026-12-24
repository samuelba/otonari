//! Playing, volumes and jumps.

use leptos::prelude::*;
use leptos::task::spawn_local;
use otonari_core::client::{PLAYS_AT_MOST, Place, Shelf, Shelves, foresee, outcome};
use otonari_core::{
    Action, Answer, Command, MediaList, MediaUri, Output, OutputId, PlayMode, ProfileId, Volume,
    Within,
};

use super::{App, Seek};
use crate::api;

/// From here on all rooms are always in view.
const DESKTOP: f64 = 1100.0;

impl App {
    pub fn execute(self, output: OutputId, action: Action) {
        if self
            .output
            .with_untracked(|shown| shown.as_ref().is_some_and(|room| room.id == output))
        {
            self.followed.update(|followed| followed.is_used = true);
        }
        let now = self.now_ms();
        let (command, shown, done) = self.state.with_untracked(|state| {
            let room = state.outputs().get(&output);
            let room = room.map_or("this room", |room| room.name.as_str());
            let done = outcome(&action, room);
            let pressed = self
                .presses
                .try_update_value(|presses| presses.press(state, &output, &action, now));
            let (command, shown) = pressed.unwrap_or_default();
            (command, shown, done)
        });
        if let Some(event) = shown {
            self.told(event);
        }
        spawn_local(async move {
            let sent = self.command(output, action).await;
            let settled = self.state.with_untracked(|state| {
                let is_done = sent.is_ok();
                self.presses
                    .try_update_value(|presses| presses.settle(state, command, is_done))
            });
            if let Some(event) = settled.flatten() {
                self.told(event);
            }
            match sent {
                Ok(()) => done.into_iter().for_each(|done| self.say(done)),
                Err(error) => {
                    self.say(error);
                    // It may show what did not happen.
                    self.load_queue_again();
                }
            }
        });
    }

    async fn command(self, output: OutputId, action: Action) -> Result<(), String> {
        let command = Command::new(output, action);
        let command = command.map_err(otonari_core::api::sentence)?;
        self.noted(api::tell("/api/command", &command).await)
    }

    /// Does `action` in the room that is in the player.
    pub fn act(self, action: Action) {
        if let Some(room) = self.leader.get_untracked() {
            self.execute(room.id, action);
        }
    }

    pub fn play_pause(self) {
        let rooms = self.leader.get_untracked().zip(self.output.get_untracked());
        let Some((leader, output)) = rooms else {
            return self.ask_for_a_room();
        };
        self.execute(output.id, press(&leader));
    }

    fn ask_for_a_room(self) {
        self.say("Choose a room first");
        let width = window().inner_width().ok().and_then(|width| width.as_f64());
        if width.is_some_and(|width| width < DESKTOP) {
            self.go("/rooms");
        }
    }

    /// Where new music plays: only in the chosen room, never in a guessed one.
    fn place(self) -> Option<Place> {
        let chosen = self.prefs.with_untracked(|prefs| prefs.output.clone())?;
        let viewer = self.viewer.get_untracked();
        self.state
            .with_untracked(|state| state.place(&chosen, viewer.as_ref()))
    }

    pub fn play(self, media: Vec<MediaUri>, mode: PlayMode) {
        match self.place() {
            Some(place) => self.play_in(place, media, None, mode),
            None => self.ask_for_a_room(),
        }
    }

    pub fn play_from(self, shelf: &Shelf, start: usize) {
        let Some(place) = self.place() else {
            return self.ask_for_a_room();
        };
        let viewer = self.viewer.get_untracked();
        let (media, within) = self.shelves.with_untracked(|shelves| {
            let list = shelves.get(viewer.as_ref(), shelf);
            list.map(|list| list.from(shelf, start)).unwrap_or_default()
        });
        self.play_in(place, media, within, PlayMode::Now);
    }

    fn play_in(
        self,
        place: Place,
        mut media: Vec<MediaUri>,
        within: Option<Within>,
        mode: PlayMode,
    ) {
        if mode == PlayMode::Now {
            self.wish.update_value(|wish| *wish += 1);
        }
        media.truncate(PLAYS_AT_MOST);
        let Ok(media) = MediaList::try_from(media) else {
            return self.say("There is nothing to play here");
        };
        let play = Action::Play {
            media,
            profile: place.profile,
            mode,
            within,
        };
        self.execute(place.output, play);
    }

    pub fn play_all(self, shelf: Shelf) {
        if let Shelf::Tracks(whole) = shelf {
            return self.play(vec![whole], PlayMode::Now);
        }
        let Some(place) = self.place() else {
            return self.ask_for_a_room();
        };
        let Some(viewer) = self.viewer.get_untracked() else {
            return;
        };
        self.wish.update_value(|wish| *wish += 1);
        let wish = self.wish.get_value();
        spawn_local(async move {
            let media = self.gather(&viewer, &shelf).await;
            if self.wish.get_value() != wish {
                return;
            }
            match media {
                Ok(media) => self.play_in(place, media, None, PlayMode::Now),
                Err(error) => self.say(error),
            }
        });
    }

    /// What is known of `shelf` and what follows it, until there is enough to play.
    async fn gather(self, viewer: &ProfileId, shelf: &Shelf) -> Result<Vec<MediaUri>, String> {
        let known = |shelves: &Shelves| shelves.known(viewer, shelf);
        let (mut media, mut next) = self.shelves.with_untracked(known);
        if media.is_empty() && matches!(shelf, Shelf::Station(_)) {
            self.say("Looking for songs…");
        }
        while let Some(offset) = next.filter(|_| media.len() < PLAYS_AT_MOST) {
            match self.ask(viewer.clone(), shelf.query(offset)).await {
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

    /// The volume to show for `room`.
    pub fn volume(self, room: &Output) -> f32 {
        let turned = self.dials.with(|dials| dials.value(&room.id));
        turned.unwrap_or_else(|| f32::from(room.volume.percent()))
    }

    pub fn turn(self, output: OutputId, value: f32) {
        let now = self.now_ms();
        let volume = self
            .dials
            .try_update(|dials| dials.turn(&output, value, now));
        self.send_volume(output, volume.flatten());
    }

    pub fn let_go(self, output: &OutputId) {
        let now = self.now_ms();
        self.dials.update(|dials| dials.let_go(output, now));
    }

    fn send_volume(self, output: OutputId, volume: Option<Volume>) {
        let Some(first) = volume else { return };
        spawn_local(async move {
            let mut next = Some(first);
            while let Some(volume) = next {
                let sent = self
                    .command(output.clone(), Action::SetVolume { volume })
                    .await;
                next = self
                    .dials
                    .try_update(|dials| dials.answered(&output, sent.is_ok()))
                    .flatten();
                if let Err(error) = sent {
                    self.say(error);
                }
            }
        });
    }

    /// Where the current track is, or where somebody wants it to go.
    pub fn position(self) -> f64 {
        self.leader
            .with(|room| room.as_ref().map_or(0.0, |room| self.position_in(room)))
    }

    #[allow(clippy::cast_precision_loss)] // tracks are not that long
    fn position_in(self, room: &Output) -> f64 {
        let now = self.now.get();
        let sought = self.seeking.with(|seek| {
            let seek = seek.as_ref().filter(|seek| is_about(seek, room))?;
            Some(seek.position)
        });
        sought.unwrap_or_else(|| room.playback.position_at(now) as f64)
    }

    /// How much of the track in `room` is over, from 0 to 1.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // not negative
    pub fn share(self, room: &Output) -> Option<f64> {
        let position = self.position_in(room).max(0.0);
        room.playback.share_of(position as u64)
    }

    pub fn seek(self, position: f64) {
        let Some(room) = self.leader.get_untracked() else {
            return;
        };
        let seek = self.seeking.get_untracked();
        let seek = seek.unwrap_or_else(|| Seek {
            track: track(&room).cloned(),
            room: room.id,
            position,
        });
        self.seeking.set(Some(Seek { position, ..seek }));
    }

    /// Forgets the jump that is being chosen.
    pub fn seek_dropped(self) {
        if self.seeking.with_untracked(Option::is_some) {
            self.seeking.set(None);
        }
    }

    pub fn seek_released(self) {
        let seek = self.seeking.get_untracked();
        self.seeking.set(None);
        let room = self.leader.get_untracked();
        // Nothing when another track has started meanwhile.
        let Some((seek, room)) = seek.zip(room).filter(|(seek, room)| is_about(seek, room)) else {
            return;
        };
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // not negative
        let position_ms = seek.position.max(0.0) as u64;
        // Shown at once: a jump back to the old position looks broken.
        let shown = self.state.with_untracked(|state| {
            foresee(state, &room.id, self.now_ms(), |playback| {
                playback.position_ms = position_ms;
            })
        });
        if let Some(event) = shown {
            self.told(event);
        }
        self.execute(room.id, Action::Seek { position_ms });
    }
}

/// What the big button of `room` does.
pub fn press(room: &Output) -> Action {
    if is_on(room) {
        Action::Pause
    } else {
        Action::Resume
    }
}

pub fn is_on(room: &Output) -> bool {
    room.playback.status.is_on()
}

fn track(room: &Output) -> Option<&MediaUri> {
    room.playback.item.as_ref()?.uri.as_ref()
}

fn is_about(seek: &Seek, room: &Output) -> bool {
    seek.room == room.id && seek.track.as_ref() == track(room)
}
