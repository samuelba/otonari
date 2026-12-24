//! What Connect devices do while the allowance to ask Spotify about them is used up.

use otonari_core::{
    Action, DeviceId, Event, Output, PlayMode, Playback, ProfileId, Status, Volume,
};

use crate::engine::{Shared, now_ms};

impl Shared {
    /// Shows what `action` did on `device` while Spotify does not tell.
    pub fn foresee_connect(&self, output: &Output, device: &DeviceId, action: &Action) {
        let user = match action {
            Action::Play { profile, .. } => self.connect_profile(output, device, profile.clone()),
            _ => self.connect_user(output, device),
        };
        let Ok(profile) = user else { return };
        let is_hidden = self.spotify(&profile).is_ok_and(|spotify| match action {
            Action::SetVolume { .. } => spotify.hides_volumes(),
            _ => spotify.hides_playback(),
        });
        if !is_hidden {
            return;
        }
        let limit = self.device_limit(device, &profile);
        self.publish(|state| {
            let known = state.outputs().get(&output.id);
            let output = known.and_then(|output| foreseen(output, profile, limit, action));
            let event = output.map(|output| Event::OutputChanged { output });
            event.into_iter().collect()
        });
    }
}

/// `output` after `action` of `profile`, if that is clear.
fn foreseen(
    output: &Output,
    profile: ProfileId,
    limit: Option<Volume>,
    action: &Action,
) -> Option<Output> {
    let mut output = output.clone();
    let now_ms = now_ms();
    let playback = &mut output.playback;
    let moved = Playback {
        position_ms: playback.position_at(now_ms),
        measured_at_ms: now_ms,
        ..playback.clone()
    };
    match action {
        Action::SetVolume { volume } => output.volume = volume.capped(limit),
        Action::SetShuffle { shuffle } => playback.shuffle = *shuffle,
        Action::SetRepeat { repeat } => playback.repeat = *repeat,
        Action::Seek { position_ms } => {
            *playback = Playback {
                position_ms: *position_ms,
                ..moved
            };
        }
        Action::Pause => {
            *playback = Playback {
                status: Status::Paused,
                ..moved
            };
        }
        Action::Resume => {
            *playback = Playback {
                status: Status::Playing,
                profile: Some(profile),
                ..moved
            };
        }
        // Nobody knows which song it is.
        Action::Play {
            mode: PlayMode::Now,
            ..
        }
        | Action::Next
        | Action::Previous => {
            *playback = Playback {
                status: Status::Playing,
                profile: Some(profile),
                item: None,
                position_ms: 0,
                ..moved
            };
        }
        _ => return None,
    }
    Some(output)
}
