//! Shows at once what a button does, because a speaker can take seconds to answer.

use std::collections::BTreeMap;

use crate::{Action, Event, OutputId, PlayMode, Playback, State, Status};

/// What a command will do to a room. What the room reports meanwhile is older.
#[derive(Debug, Clone, Copy)]
struct Pressed {
    command: u64,
    shown: Status,
    reported: Status,
}

/// The rooms that were told to play or pause, until they have done it.
#[derive(Debug, Clone, Default)]
pub struct Presses {
    rooms: BTreeMap<OutputId, Pressed>,
    count: u64,
}

impl Presses {
    /// The number of the last command.
    pub const fn last(&self) -> u64 {
        self.count
    }

    /// Notes that `output` was told to do `action`. Returns the number of this command, and what
    /// to show already.
    pub fn press(
        &mut self,
        state: &State,
        output: &OutputId,
        action: &Action,
        now_ms: u64,
    ) -> (u64, Option<Event>) {
        self.count += 1;
        let status = match action {
            Action::Pause => Status::Paused,
            Action::Resume => Status::Playing,
            Action::Play {
                mode: PlayMode::Now,
                ..
            } => Status::Loading,
            _ => return (self.count, None),
        };
        if let Some(leader) = state.leader(output) {
            let before = self.rooms.get(&leader.id);
            let reported = before.map_or(leader.playback.status, |before| before.reported);
            let pressed = Pressed {
                command: self.count,
                shown: status,
                reported,
            };
            self.rooms.insert(leader.id.clone(), pressed);
        }
        let shown = foresee(state, output, now_ms, |playback| playback.status = status);
        (self.count, shown)
    }

    /// Keeps what was pressed on the screen while rooms report what they did before.
    pub fn hold(&mut self, event: &mut Event) {
        let reported = match event {
            Event::PlaybackChanged { output, playback } => vec![(&*output, playback)],
            Event::OutputChanged { output } => vec![(&output.id, &mut output.playback)],
            Event::Snapshot { outputs, .. } => {
                let outputs = outputs.iter_mut();
                outputs.map(|one| (&one.id, &mut one.playback)).collect()
            }
            _ => return,
        };
        for (output, playback) in reported {
            if let Some(pressed) = self.rooms.get_mut(output) {
                pressed.reported = playback.status;
                // A list may still grow long after it has started. Before that, the old music pauses.
                let has_started = playback.status == Status::Playing;
                if pressed.shown != Status::Loading || !has_started {
                    playback.status = pressed.shown;
                }
            }
        }
    }

    /// After `command` was carried out, or failed and changed nothing. Returns what to show then.
    pub fn settle(&mut self, state: &State, command: u64, is_done: bool) -> Option<Event> {
        let mut rooms = self.rooms.iter();
        let (output, _) = rooms.find(|(_, pressed)| pressed.command == command)?;
        let output = output.clone();
        let pressed = self.rooms.remove(&output).filter(|_| !is_done)?;
        let room = state.outputs().get(&output)?;
        let playback = Playback {
            status: pressed.reported,
            ..room.playback.clone()
        };
        Some(Event::PlaybackChanged { output, playback })
    }
}

/// What a command will change in the room that leads `output`, until the speaker tells.
pub fn foresee(
    state: &State,
    output: &OutputId,
    now_ms: u64,
    change: impl FnOnce(&mut Playback),
) -> Option<Event> {
    let leader = state.leader(output)?;
    let mut playback = Playback {
        position_ms: leader.playback.position_at(now_ms),
        measured_at_ms: now_ms,
        ..leader.playback.clone()
    };
    change(&mut playback);
    let output = leader.id.clone();
    Some(Event::PlaybackChanged { output, playback })
}

/// Says what `action` did in `room`, if that is not obvious.
pub fn outcome(action: &Action, room: &str) -> Option<String> {
    match action {
        Action::Play {
            mode: PlayMode::Next,
            ..
        } => Some(format!("Plays next in {room}")),
        Action::Play {
            mode: PlayMode::Last,
            ..
        } => Some(format!("Added to the queue in {room}")),
        Action::StartSleepTimer { minutes } => Some(format!("{room} pauses in {minutes} minutes")),
        Action::CancelSleepTimer => Some(format!("{room} keeps playing")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Output;

    fn room(status: Status) -> Event {
        let mut output = Output::new(OutputId::Local, "Study");
        output.playback.status = status;
        Event::OutputChanged { output }
    }

    fn status(state: &State) -> Status {
        state.outputs()[&OutputId::Local].playback.status
    }

    #[test]
    fn a_button_stays_pressed_until_the_speaker_did_it() {
        let mut state = State::default().apply(room(Status::Playing));
        let mut presses = Presses::default();
        let (pause, shown) = presses.press(&state, &OutputId::Local, &Action::Pause, 5);
        state = state.apply(shown.unwrap());
        assert_eq!(status(&state), Status::Paused);
        let mut old = room(Status::Playing);
        presses.hold(&mut old);
        state = state.apply(old);
        assert_eq!(status(&state), Status::Paused);
        assert_eq!(presses.settle(&state, pause, true), None);
        let mut later = room(Status::Playing);
        presses.hold(&mut later);
        assert_eq!(status(&state.apply(later)), Status::Playing);
    }

    #[test]
    fn a_failed_command_shows_what_the_speaker_last_said() {
        let mut state = State::default().apply(room(Status::Playing));
        let mut presses = Presses::default();
        let (pause, shown) = presses.press(&state, &OutputId::Local, &Action::Pause, 5);
        state = state.apply(shown.unwrap());
        let back = presses.settle(&state, pause, false).unwrap();
        assert_eq!(status(&state.apply(back)), Status::Playing);
        let (next, shown) = presses.press(&State::default(), &OutputId::Local, &Action::Next, 5);
        assert_eq!((next, shown), (2, None));
    }

    #[test]
    fn only_what_is_not_obvious_is_told() {
        let minutes = 30.try_into().unwrap();
        let sleep = Action::StartSleepTimer { minutes };
        assert_eq!(
            outcome(&sleep, "Study").as_deref(),
            Some("Study pauses in 30 minutes")
        );
        assert_eq!(outcome(&Action::Pause, "Study"), None);
    }
}
