//! Follows Spotify Connect devices. Spotify sends no events, so they are asked for, but only while
//! somebody looks: requests count against the household's allowance.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use otonari_core::{DeviceId, Event, Output, OutputId, ProfileId, State, Status};
use otonari_spotify::Spotify;
use tokio::time::{Instant, sleep, timeout};

use crate::engine::{Shared, lock};

const WHILE_PLAYING: Duration = Duration::from_secs(5);
const OTHERWISE: Duration = Duration::from_secs(30);
/// A device needs a moment until Spotify knows what it does.
pub const SETTLE: Duration = Duration::from_millis(400);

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
            matches!(output.id, OutputId::Connect(_)) && output.playback.status == Status::Playing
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
            let taken = known.is_some_and(|known| known.playback.status == Status::Playing);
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
            ..output.clone()
        };
        (everything || old != Some(&output)).then_some(Event::OutputChanged { output })
    });
    gone.chain(changed).collect()
}
