//! Turns what speakers report into events for clients.

use std::collections::BTreeMap;

use otonari_core::{Event, Output, OutputId, Playback, ProfileId, State};
use otonari_sonos::monitor::Update;
use otonari_sonos::topology::Room;
use otonari_sonos::transport::TransportChange;

use crate::Settings;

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
    Playback {
        status: change.status.unwrap_or(old.status),
        position_ms: position_ms.unwrap_or(if same { old.position_at(now_ms) } else { 0 }),
        measured_at_ms: now_ms,
        shuffle: change.mode.map_or(old.shuffle, |mode| mode.shuffle),
        repeat: change.mode.map_or(old.repeat, |mode| mode.repeat),
        item,
        profile,
    }
}
