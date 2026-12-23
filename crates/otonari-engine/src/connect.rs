//! Follows Spotify Connect devices. Spotify sends no events, so they are asked for, but only while
//! somebody looks: requests count against the household's allowance.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use otonari_core::{DeviceId, Event, Output, OutputId, Playback, ProfileId, State, Status};
use otonari_spotify::Spotify;
use tokio::time::{Instant, sleep, timeout};

use crate::engine::{Shared, lock};

const WHILE_PLAYING: Duration = Duration::from_secs(5);
const OTHERWISE: Duration = Duration::from_secs(30);
/// A device needs a moment until Spotify knows what it does.
pub const SETTLE: Duration = Duration::from_millis(400);

/// Whatever is heard has moved on after this long.
const STALLED_AFTER_MS: u64 = 3_000;

/// After a failure an account is left alone, each time twice as long.
const REST: Duration = Duration::from_secs(30);
const LONGEST_REST: Duration = Duration::from_secs(15 * 60);
/// Failures in a row after which its devices are taken for gone.
const PATIENCE: u32 = 2;

/// An account that Spotify gave no answer for.
struct Failing {
    spotify: Spotify,
    failures: u32,
    until: Instant,
}

type Found = BTreeMap<OutputId, Output>;

pub async fn follow(shared: Arc<Shared>) {
    let mut failing = BTreeMap::new();
    let mut after_command = false;
    loop {
        if shared.has_listeners() {
            let started = Instant::now();
            look(&shared, &mut failing, after_command).await;
            shared.looked.send_replace(Some(started));
        }
        let playing = shared.state().outputs().values().any(|output| {
            matches!(output.id, OutputId::Connect(_)) && output.playback.status.is_on()
        });
        let pause = if playing { WHILE_PLAYING } else { OTHERWISE };
        after_command = timeout(pause, shared.look.notified()).await.is_ok();
        if after_command {
            sleep(SETTLE).await;
        }
    }
}

/// With `everything`, also tells what is as before: somebody may expect that a command changed it.
async fn look(shared: &Shared, failing: &mut BTreeMap<ProfileId, Failing>, everything: bool) {
    let asked = Instant::now();
    let mut outputs = Found::new();
    let mut devices: BTreeMap<DeviceId, Vec<ProfileId>> = BTreeMap::new();
    let accounts = shared.accounts();
    failing.retain(|id, failed| {
        let mut accounts = accounts.iter();
        accounts.any(|(one, spotify)| one == id && spotify.same_login(&failed.spotify))
    });
    for (profile, spotify) in accounts {
        let (found, is_new) = ask(shared, &profile, &spotify, failing).await;
        for output in found {
            let OutputId::Connect(device) = &output.id else {
                continue;
            };
            devices
                .entry(device.clone())
                .or_default()
                .push(profile.clone());
            let known = outputs.get(&output.id);
            let taken = known.is_some_and(|known| known.playback.status.is_on());
            if output.playback.profile.as_ref() == Some(&profile) && !taken {
                if is_new && output.playback.status == Status::Playing {
                    shared.found_playing(device, &profile, asked);
                }
                outputs.insert(output.id.clone(), output);
            } else {
                outputs.entry(output.id.clone()).or_insert(output);
            }
        }
    }
    *lock(&shared.devices) = devices;
    outputs.retain(|id, _| !shared.is_here(id));
    shared.tell_here(false);
    shared.publish(|state| events(state, &shared.settings().rooms, outputs, everything));
}

/// The devices of one account, and whether they are news. While it fails now and then they are
/// those from last time.
async fn ask(
    shared: &Shared,
    profile: &ProfileId,
    spotify: &Spotify,
    failing: &mut BTreeMap<ProfileId, Failing>,
) -> (Vec<Output>, bool) {
    let before = failing.get(profile).map_or(0, |failed| failed.failures);
    let resting = failing.get(profile).map(|failed| failed.until);
    if resting.is_none_or(|until| until <= Instant::now()) {
        match tokio::try_join!(spotify.devices(), spotify.playing()) {
            Ok((mut found, playing)) => {
                failing.remove(profile);
                if let Some(mut playing) = playing
                    && let Some(output) = found.iter_mut().find(|output| output.id == playing.id)
                {
                    playing.playback.profile = Some(profile.clone());
                    *output = playing;
                }
                return (found, true);
            }
            Err(error) => {
                let error = shared.failed(profile, spotify, error);
                tracing::warn!(error = &error as &dyn std::error::Error, %profile, "cannot ask for Connect devices");
                let rest = REST.saturating_mul(1 << before.min(8)).min(LONGEST_REST);
                let failed = Failing {
                    spotify: spotify.clone(),
                    failures: before + 1,
                    until: Instant::now() + rest,
                };
                failing.insert(profile.clone(), failed);
            }
        }
    }
    if failing
        .get(profile)
        .is_none_or(|failed| failed.failures > PATIENCE)
    {
        return (Vec::new(), false);
    }
    let state = shared.state().clone();
    let devices = lock(&shared.devices);
    let seen = |id: &OutputId| match id {
        OutputId::Connect(id) => devices.get(id).is_some_and(|all| all.contains(profile)),
        _ => false,
    };
    let outputs = state.outputs().values().filter(|output| seen(&output.id));
    (outputs.cloned().collect(), false)
}

fn events(
    state: &State,
    owners: &BTreeMap<OutputId, ProfileId>,
    outputs: Found,
    everything: bool,
) -> Vec<Event> {
    // Speakers also show up here, but Otonari reaches them directly.
    let rooms: BTreeSet<_> = state
        .outputs()
        .values()
        .filter(|output| matches!(output.id, OutputId::Sonos(_)))
        .map(|output| output.name.as_str())
        .collect();
    let outputs: BTreeMap<_, _> = outputs
        .into_iter()
        .filter(|(_, output)| !rooms.contains(output.name.as_str()))
        .collect();
    let gone = state
        .outputs()
        .keys()
        .filter(|id| matches!(id, OutputId::Connect(_)) && !outputs.contains_key(id))
        .map(|output| Event::OutputGone {
            output: output.clone(),
        });
    let changed = outputs.values().filter_map(|output| {
        let old = state.outputs().get(&output.id);
        let output = Output {
            default_profile: owners.get(&output.id).cloned(),
            playback: match old {
                Some(old) => compared(&old.playback, output.playback.clone()),
                None => output.playback.clone(),
            },
            ..output.clone()
        };
        (everything || old != Some(&output)).then_some(Event::OutputChanged { output })
    });
    gone.chain(changed).collect()
}

/// Spotify says that a browser tab plays even while the browser holds it back. Only a position that
/// stays where it was gives that away.
fn compared(old: &Playback, new: Playback) -> Playback {
    let stays = new.status == Status::Playing
        && matches!(old.status, Status::Playing | Status::Stalled)
        && new.item.is_some()
        && (&new.item, new.position_ms) == (&old.item, old.position_ms);
    if !stays {
        return new;
    }
    let since = new.measured_at_ms.saturating_sub(old.measured_at_ms);
    let status = if since >= STALLED_AFTER_MS {
        Status::Stalled
    } else {
        old.status
    };
    Playback {
        status,
        measured_at_ms: old.measured_at_ms,
        ..new
    }
}

#[cfg(test)]
mod tests {
    use otonari_core::Item;

    use super::*;

    fn tab(status: Status, position_ms: u64, measured_at_ms: u64) -> Output {
        let item = Item {
            uri: None,
            title: "Song".into(),
            artist: "Artist".into(),
            album: "Album".into(),
            art_url: None,
            duration_ms: Some(200_000),
        };
        let mut output = Output::new("connect:tab".parse().unwrap(), "Web Player (Chrome)");
        output.playback = Playback {
            status,
            item: Some(item),
            position_ms,
            measured_at_ms,
            ..Playback::default()
        };
        output
    }

    /// What is known after Spotify told all of `reports`, one after the other.
    fn after(reports: impl IntoIterator<Item = Output>) -> Playback {
        let state = reports.into_iter().fold(State::default(), |state, output| {
            let found = Found::from([(output.id.clone(), output)]);
            let events = events(&state, &BTreeMap::new(), found, false);
            events.into_iter().fold(state, State::apply)
        });
        let mut outputs = state.outputs().values();
        outputs.next().unwrap().playback.clone()
    }

    #[test]
    fn a_device_that_does_not_get_on_is_stalled() {
        let stuck = |at| tab(Status::Playing, 0, at);
        let playback = after([stuck(1_000), stuck(6_000)]);
        assert_eq!(playback.status, Status::Stalled);
        assert_eq!(playback.position_at(9_000), 0);
        let still = after([stuck(1_000), stuck(6_000), stuck(6_400), stuck(11_000)]);
        assert_eq!(still.status, Status::Stalled);
    }

    #[test]
    fn a_device_that_gets_on_plays() {
        let playing = |position, at| tab(Status::Playing, position, at);
        let playback = after([playing(0, 1_000), playing(5_000, 6_000)]);
        assert_eq!(playback.status, Status::Playing);
        let woken = after([playing(0, 1_000), playing(0, 6_000), playing(700, 11_000)]);
        assert_eq!(woken.status, Status::Playing);
        assert_eq!(woken.position_at(12_000), 1_700);
    }

    #[test]
    fn a_device_has_a_moment_to_start() {
        let playing = |at| tab(Status::Playing, 0, at);
        let soon = after([playing(1_000), playing(1_400)]);
        assert_eq!(soon.status, Status::Playing);
        let resumed = after([
            playing(1_000),
            tab(Status::Paused, 0, 6_000),
            playing(11_000),
        ]);
        assert_eq!(resumed.status, Status::Playing);
    }

    #[test]
    fn an_advert_does_not_tell_how_far_it_is() {
        let advert = |at| {
            let mut output = tab(Status::Playing, 0, at);
            output.playback.item = None;
            output
        };
        let playback = after([advert(1_000), advert(6_000)]);
        assert_eq!(playback.status, Status::Playing);
    }
}
