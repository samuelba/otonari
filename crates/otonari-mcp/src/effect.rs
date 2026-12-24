//! Whether what a command did can be seen already.

use otonari_core::{Action, OutputId, PlayMode, State, Status};

/// Whether `room` shows in `now` what `action` did to it since `before`.
pub fn shows(before: &State, now: &State, room: &OutputId, action: &Action) -> bool {
    let (Some(shown), Some(leader)) = (now.outputs().get(room), now.leader(room)) else {
        return false;
    };
    let playback = &leader.playback;
    match action {
        Action::Play { mode, .. } => *mode != PlayMode::Now || playback.status.is_on(),
        Action::Resume => playback.status.is_on(),
        Action::Pause => !playback.status.is_on(),
        Action::Next | Action::Previous => before.leader(room).is_none_or(|before| {
            let time = playback.measured_at_ms;
            playback.item != before.playback.item
                || playback.position_ms < before.playback.position_at(time)
        }),
        Action::SetShuffle { shuffle } => playback.shuffle == *shuffle,
        Action::SetRepeat { repeat } => playback.repeat == *repeat,
        Action::SetMuted { muted } => shown.muted == *muted,
        Action::Leave => leader.id == *room && now.group(room).len() == 1,
        _ => true,
    }
}

pub fn is_new_music(action: &Action) -> bool {
    matches!(action, Action::Play { mode, .. } if *mode == PlayMode::Now)
}

pub fn loads(state: &State, room: &OutputId) -> bool {
    let leader = state.leader(room);
    leader.is_some_and(|leader| leader.playback.status == Status::Loading)
}

#[cfg(test)]
mod tests {
    use otonari_core::{Event, Item, Output, Playback, Repeat};

    use super::*;

    fn playing(title: &str, position_ms: u64, measured_at_ms: u64) -> Playback {
        Playback {
            status: Status::Playing,
            item: Some(Item {
                uri: None,
                title: title.into(),
                artist: String::new(),
                album: String::new(),
                art_url: None,
                duration_ms: Some(200_000),
            }),
            position_ms,
            measured_at_ms,
            ..Playback::default()
        }
    }

    fn state(playback: Playback) -> State {
        let mut output = Output::new("sonos:RINCON_1".parse().unwrap(), "Office");
        output.playback = playback;
        State::default().apply(Event::OutputChanged { output })
    }

    fn is_seen(action: &Action, now: Playback) -> bool {
        let before = state(playing("Old", 10_000, 0));
        let room = "sonos:RINCON_1".parse().unwrap();
        shows(&before, &state(now), &room, action)
    }

    #[test]
    fn a_skip_shows_in_the_song_or_where_it_is() {
        for skip in [Action::Next, Action::Previous] {
            assert!(is_seen(&skip, playing("New", 90_000, 500)));
            assert!(is_seen(&skip, playing("Old", 0, 500)), "it starts again");
            assert!(!is_seen(&skip, playing("Old", 10_500, 500)));
        }
    }

    #[test]
    fn what_was_asked_for_has_to_show() {
        let old = || playing("Old", 10_500, 500);
        let paused = || Playback {
            status: Status::Paused,
            ..old()
        };
        assert!(!is_seen(&Action::Pause, old()) && is_seen(&Action::Pause, paused()));
        assert!(is_seen(&Action::Resume, old()) && !is_seen(&Action::Resume, paused()));
        let one = Action::SetRepeat {
            repeat: Repeat::One,
        };
        assert!(!is_seen(&one, old()));
        let shuffle = Action::SetShuffle { shuffle: false };
        assert!(is_seen(&shuffle, old()));
        assert!(!is_seen(&Action::SetMuted { muted: true }, old()));
    }
}
