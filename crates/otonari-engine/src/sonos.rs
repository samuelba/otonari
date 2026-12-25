//! Turns what speakers report into events for clients.

use std::collections::BTreeMap;

use otonari_core::{Event, Output, OutputId, Playback, ProfileId, State, Status, Trouble};
use otonari_sonos::monitor::Update;
use otonari_sonos::topology::Room;
use otonari_sonos::transport::TransportChange;

use crate::Settings;

/// Speakers tell the position in whole seconds, and need a moment to do so.
const ROUNDING_MS: u64 = 1500;
/// Unless a song that did not play stopped the music, nobody asks about it after this long.
const OLD_NEWS_MS: u64 = 60_000;

pub fn events(state: &State, settings: &Settings, update: Update, now_ms: u64) -> Vec<Event> {
    match update {
        Update::Rooms(rooms) => rooms_changed(state, &settings.rooms, &rooms),
        Update::Transport {
            room,
            change,
            position_ms,
        } => {
            let output = OutputId::Sonos(room);
            let Some(old) = state.outputs().get(&output) else {
                return Vec::new();
            };
            let playback = played(&old.playback, settings, change, position_ms, now_ms);
            vec![Event::PlaybackChanged { output, playback }]
        }
        Update::Rendering { room, change } => {
            let output = OutputId::Sonos(room);
            let Some(old) = state.outputs().get(&output) else {
                return Vec::new();
            };
            let volume = change.volume.unwrap_or(old.volume);
            let muted = change.muted.unwrap_or(old.muted);
            if (volume, muted) == (old.volume, old.muted) {
                return Vec::new();
            }
            vec![Event::VolumeChanged {
                output,
                volume,
                muted,
            }]
        }
    }
}

fn rooms_changed(
    state: &State,
    defaults: &BTreeMap<OutputId, ProfileId>,
    rooms: &[Room],
) -> Vec<Event> {
    let id = |room: &Room| OutputId::Sonos(room.uuid.clone());
    let gone = state
        .outputs()
        .keys()
        .filter(|output| matches!(output, OutputId::Sonos(_)))
        .filter(|output| !rooms.iter().any(|room| id(room) == **output))
        .map(|output| Event::OutputGone {
            output: output.clone(),
        });
    let changed = rooms.iter().filter_map(|room| {
        let old = state.outputs().get(&id(room));
        let base = old.cloned();
        let output = Output {
            name: room.name.clone(),
            follows: (room.coordinator != room.uuid)
                .then(|| OutputId::Sonos(room.coordinator.clone())),
            default_profile: defaults.get(&id(room)).cloned(),
            ..base.unwrap_or_else(|| Output::new(id(room), &room.name))
        };
        (old != Some(&output)).then_some(Event::OutputChanged { output })
    });
    gone.chain(changed).collect()
}

fn played(
    old: &Playback,
    settings: &Settings,
    change: TransportChange,
    position_ms: Option<u64>,
    now_ms: u64,
) -> Playback {
    let profile = match (change.account_serial, &change.item) {
        (Some(serial), _) => settings.by_serial(serial).cloned(),
        (None, Some(_)) => None,
        (None, None) => old.profile.clone(),
    };
    let item = change.item.unwrap_or_else(|| old.item.clone());
    let same = item == old.item;
    let expected = if same { old.position_at(now_ms) } else { 0 };
    let position_ms = position_ms.filter(|told| !same || told.abs_diff(expected) > ROUNDING_MS);
    let status = change.status.unwrap_or(old.status);
    let failed = change.failure.map(|failure| Trouble {
        title: failure.title,
        cause: failure.cause,
        since_ms: now_ms,
    });
    let known = old.trouble.clone().filter(|trouble| {
        status == Status::Stopped || now_ms.saturating_sub(trouble.since_ms) < OLD_NEWS_MS
    });
    Playback {
        status,
        position_ms: position_ms.unwrap_or(expected),
        measured_at_ms: now_ms,
        shuffle: change.mode.map_or(old.shuffle, |mode| mode.shuffle),
        repeat: change.mode.map_or(old.repeat, |mode| mode.repeat),
        crossfade: change.crossfade.or(old.crossfade),
        item,
        profile,
        trouble: failed.or(known),
    }
}

#[cfg(test)]
mod tests {
    use otonari_core::Cause;
    use otonari_sonos::transport::Failure;

    use super::*;

    #[test]
    fn a_song_that_did_not_play_is_remembered_until_others_have() {
        let tell = |old: &Playback, change, now_ms| {
            played(old, &Settings::default(), change, None, now_ms)
        };
        let is = |status| TransportChange {
            status: Some(status),
            ..TransportChange::default()
        };
        let failed = TransportChange {
            failure: Some(Box::new(Failure {
                title: "Song".into(),
                cause: Cause::NotAllowed,
            })),
            ..TransportChange::default()
        };
        let failed = tell(&Playback::default(), failed, 1000);
        assert_eq!(failed.trouble.as_ref().unwrap().title, "Song");
        let stopped = tell(&failed, is(Status::Stopped), 1000 + 2 * OLD_NEWS_MS);
        assert!(stopped.trouble.is_some(), "it is still why nothing plays");
        let soon = tell(&failed, is(Status::Playing), 2000);
        assert!(soon.trouble.is_some());
        let later = tell(&failed, is(Status::Playing), 1000 + OLD_NEWS_MS);
        assert_eq!(later.trouble, None);
        let paused = tell(&soon, is(Status::Paused), 1000 + OLD_NEWS_MS);
        assert_eq!(paused.trouble, None);
    }

    #[test]
    fn the_position_runs_smoothly_and_still_jumps() {
        let old = Playback {
            status: Status::Playing,
            position_ms: 40_700,
            measured_at_ms: 1000,
            ..Playback::default()
        };
        let told = |position_ms| {
            let change = TransportChange::default();
            let now = played(&old, &Settings::default(), change, Some(position_ms), 2000);
            now.position_ms
        };
        assert_eq!(told(41_000), 41_700, "only rounded");
        assert_eq!(told(90_000), 90_000);
        assert_eq!(told(0), 0);
    }
}
