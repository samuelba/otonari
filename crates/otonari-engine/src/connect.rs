//! Follows Spotify Connect devices. Spotify sends no events, so they are asked for, but only while
//! somebody looks: requests count against the household's allowance.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use futures::future::OptionFuture;
use otonari_core::{DeviceId, Event, Output, OutputId, Playback, ProfileId, State, Status};
use otonari_spotify::{Spotify, SpotifyError};
use tokio::time::{Instant, sleep, timeout};

use crate::engine::{Shared, lock};

/// Between two questions about what an account plays.
const WHILE_PLAYING: Duration = Duration::from_secs(15);
const WHILE_SILENT: Duration = Duration::from_secs(2 * 60);
/// After a command, and when a song is about to end.
const SOON: Duration = Duration::from_secs(5);
/// Spotify knows about the next song a moment after it began.
const NEXT_SONG: Duration = Duration::from_secs(1);
/// Between two questions about which devices there are. One that starts to play shows up earlier.
const DEVICES: Duration = Duration::from_secs(5 * 60);
/// Somebody may have started to look meanwhile.
const LONGEST_SLEEP: Duration = Duration::from_secs(30);
/// A device needs a moment until Spotify knows what it does.
pub const SETTLE: Duration = Duration::from_millis(400);

/// Whatever is heard has moved on after this long.
const STALLED_AFTER_MS: u64 = 3_000;

/// After a failure an account is left alone, each time twice as long.
const REST: Duration = Duration::from_secs(30);
const LONGEST_REST: Duration = Duration::from_secs(15 * 60);
/// Failures in a row after which its devices are taken for gone.
const PATIENCE: u32 = 2;

/// Something that an account is asked again and again.
#[derive(Debug, Clone, Copy)]
struct Question {
    due: Instant,
    failures: u32,
}

impl Question {
    fn new() -> Self {
        Self::answered(Duration::ZERO)
    }

    fn answered(pause: Duration) -> Self {
        Self {
            due: Instant::now() + pause,
            failures: 0,
        }
    }

    fn failed(self, error: &SpotifyError) -> Self {
        // It says itself how long it takes, and the devices are still there.
        if let SpotifyError::QuotaExceeded(wait) = error {
            return Self {
                due: Instant::now() + (*wait).max(SOON),
                ..self
            };
        }
        let rest = REST.saturating_mul(1 << self.failures.min(8));
        Self {
            due: Instant::now() + rest.min(LONGEST_REST),
            failures: self.failures + 1,
        }
    }

    fn is_due(self, at_once: bool) -> bool {
        self.due <= Instant::now() || (at_once && self.failures == 0)
    }

    const fn is_hopeless(self) -> bool {
        self.failures > PATIENCE
    }
}

/// What is known about the devices of an account.
#[derive(Debug)]
struct Account {
    spotify: Spotify,
    devices: Vec<Output>,
    list: Question,
    playback: Question,
}

impl Account {
    fn new(spotify: Spotify) -> Self {
        Self {
            spotify,
            devices: Vec::new(),
            list: Question::new(),
            playback: Question::new(),
        }
    }
}

/// The devices of one account in one look.
struct Seen {
    profile: ProfileId,
    outputs: Vec<Output>,
    /// Whether Spotify has just told what they play.
    is_new: bool,
}

type Accounts = BTreeMap<ProfileId, Account>;
type Found = BTreeMap<OutputId, Output>;

pub async fn follow(shared: Arc<Shared>) {
    let mut accounts = Accounts::new();
    let mut at_once = false;
    loop {
        let mut pause = LONGEST_SLEEP;
        if shared.has_listeners() {
            let started = Instant::now();
            look(&shared, &mut accounts, at_once).await;
            if at_once {
                shared.looked.send_replace(Some(started));
            }
            let due = accounts.values().flat_map(|one| [one.list, one.playback]);
            if let Some(next) = due.map(|question| question.due).min() {
                pause = pause.min(next.saturating_duration_since(Instant::now()));
            }
        }
        at_once = timeout(pause, shared.look.notified()).await.is_ok();
        if at_once {
            sleep(SETTLE).await;
        }
    }
}

/// Asks what is due. With `at_once` it asks everything, and also tells what is as before: somebody
/// may expect that a command changed it.
async fn look(shared: &Shared, known: &mut Accounts, at_once: bool) {
    let asked = Instant::now();
    let accounts = shared.accounts();
    known.retain(|id, account| {
        let mut accounts = accounts.iter();
        accounts.any(|(one, spotify)| one == id && spotify.same_login(&account.spotify))
    });
    let mut found = Vec::new();
    for (profile, spotify) in accounts {
        let account = known
            .entry(profile.clone())
            .or_insert_with(|| Account::new(spotify));
        let (outputs, is_new) = ask(shared, &profile, account, at_once).await;
        found.push(Seen {
            profile,
            outputs,
            is_new,
        });
    }
    *lock(&shared.devices) = who_sees(&found);
    let (mut outputs, playing) = merged(found);
    for (device, profile) in playing {
        shared.found_playing(&device, &profile, asked);
    }
    outputs.retain(|id, _| !shared.is_here(id));
    shared.tell_here(false);
    shared.publish(|state| events(state, &shared.settings().rooms, outputs, at_once));
}

fn who_sees(found: &[Seen]) -> BTreeMap<DeviceId, Vec<ProfileId>> {
    let mut devices: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for seen in found {
        for output in &seen.outputs {
            if let OutputId::Connect(device) = &output.id {
                let who = devices.entry(device.clone()).or_default();
                who.push(seen.profile.clone());
            }
        }
    }
    devices
}

/// Every device once, and who has just been found playing where. News count more than what another
/// account saw before.
fn merged(mut found: Vec<Seen>) -> (Found, Vec<(DeviceId, ProfileId)>) {
    let (mut all, mut playing) = (Found::new(), Vec::new());
    found.sort_by_key(|seen| !seen.is_new);
    for Seen {
        profile,
        outputs,
        is_new,
    } in found
    {
        for output in outputs {
            let OutputId::Connect(device) = &output.id else {
                continue;
            };
            let known = all.get(&output.id);
            let taken = known.is_some_and(|known: &Output| known.playback.status.is_on());
            if output.playback.profile.as_ref() == Some(&profile) && !taken {
                if is_new && output.playback.status == Status::Playing {
                    playing.push((device.clone(), profile.clone()));
                }
                all.insert(output.id.clone(), output);
            } else {
                all.entry(output.id.clone()).or_insert(output);
            }
        }
    }
    (all, playing)
}

/// The devices of one account, and whether it is news what they play. What was not asked, or not
/// answered now and then, is as before.
async fn ask(
    shared: &Shared,
    profile: &ProfileId,
    account: &mut Account,
    at_once: bool,
) -> (Vec<Output>, bool) {
    let spotify = account.spotify.clone();
    let list = account.list.is_due(at_once).then(|| spotify.devices());
    let playback = account.playback.is_due(at_once);
    let playback = playback.then(|| spotify.playing());
    let (list, playback) = tokio::join!(OptionFuture::from(list), OptionFuture::from(playback));
    let failed = |question: Question, error| {
        let next = question.failed(&error);
        let error = shared.failed(profile, &spotify, error);
        tracing::warn!(error = &error as &dyn std::error::Error, %profile, "cannot ask for Connect devices");
        next
    };
    let is_new_list = matches!(list, Some(Ok(_)));
    match list {
        Some(Ok(devices)) => {
            account.devices = devices;
            account.list = Question::answered(DEVICES);
        }
        Some(Err(error)) => account.list = failed(account.list, error),
        None => {}
    }
    let state = shared.state().clone();
    let playback = match playback {
        Some(Ok(playing)) => {
            let shown = playing.as_ref().filter(|output| {
                !shared.is_here(&output.id) && !rooms(&state).contains(output.name.as_str())
            });
            let pause = if at_once { SOON } else { pause(shown) };
            account.playback = Question::answered(pause);
            Some(playing)
        }
        Some(Err(error)) => {
            account.playback = failed(account.playback, error);
            None
        }
        None => None,
    };
    if account.list.is_hopeless() || account.playback.is_hopeless() {
        return (Vec::new(), false);
    }
    let is_new = playback.is_some();
    let outputs = account.devices.iter().map(|device| {
        let before = state.outputs().get(&device.id);
        let own = before.map(|output| &output.playback);
        let own = own.filter(|playback| !is_new && playback.profile.as_ref() == Some(profile));
        let output = before.filter(|_| !is_new_list).unwrap_or(device);
        Output {
            playback: own.cloned().unwrap_or_default(),
            ..output.clone()
        }
    });
    let mut outputs: Vec<_> = outputs.collect();
    if let Some(mut playing) = playback.flatten() {
        playing.playback.profile = Some(profile.clone());
        if let Some(output) = outputs.iter_mut().find(|output| output.id == playing.id) {
            *output = playing;
        } else if !is_new_list && playing.playback.status == Status::Playing {
            // One that is only paused may be gone.
            account.devices.push(playing.clone());
            outputs.push(playing);
        }
    }
    (outputs, is_new)
}

/// How long nothing new is expected from an account with the device `playing`.
fn pause(playing: Option<&Output>) -> Duration {
    let playback = playing.map(|output| &output.playback);
    let Some(playback) = playback.filter(|playback| playback.status == Status::Playing) else {
        return WHILE_SILENT;
    };
    let length = playback.item.as_ref().and_then(|item| item.duration_ms);
    let left = length.map(|length| length.saturating_sub(playback.position_ms));
    left.map_or(WHILE_PLAYING, |left| {
        (Duration::from_millis(left) + NEXT_SONG).clamp(SOON, WHILE_PLAYING)
    })
}

/// The names of the Sonos rooms.
fn rooms(state: &State) -> BTreeSet<&str> {
    let outputs = state.outputs().values();
    let rooms = outputs.filter(|output| matches!(output.id, OutputId::Sonos(_)));
    rooms.map(|output| output.name.as_str()).collect()
}

fn events(
    state: &State,
    owners: &BTreeMap<OutputId, ProfileId>,
    outputs: Found,
    everything: bool,
) -> Vec<Event> {
    // Speakers also show up here, but Otonari reaches them directly.
    let rooms = rooms(state);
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
    fn accounts_that_play_nothing_are_asked_rarely() {
        let at = |status, position| pause(Some(&tab(status, position, 0)));
        assert_eq!(pause(None), WHILE_SILENT);
        assert_eq!(at(Status::Paused, 0), WHILE_SILENT);
        assert_eq!(at(Status::Playing, 0), WHILE_PLAYING);
        assert_eq!(at(Status::Playing, 192_000), Duration::from_secs(9));
        for end in [199_000, 200_000, 300_000] {
            assert_eq!(at(Status::Playing, end), SOON);
        }
    }

    #[test]
    fn a_question_rests_after_failures_and_waits_for_the_allowance() {
        let is_in = |question: Question, pause: Duration| {
            let left = question.due.saturating_duration_since(Instant::now());
            left <= pause && left + Duration::from_secs(10) > pause
        };
        assert!(Question::new().is_due(false));
        let answered = Question::answered(DEVICES);
        assert!(!answered.is_due(false) && answered.is_due(true));

        let once = answered.failed(&SpotifyError::Down(502));
        assert!(is_in(once, REST) && !once.is_hopeless());
        assert!(!once.is_due(true), "commands do not disturb the rest");
        let often = (0..20).fold(once, |one, _| one.failed(&SpotifyError::Down(502)));
        assert!(is_in(often, LONGEST_REST) && often.is_hopeless());

        let wait = Duration::from_secs(2_600);
        let refused = SpotifyError::QuotaExceeded(wait);
        let blocked = (0..9).fold(answered, |one, _| one.failed(&refused));
        assert!(is_in(blocked, wait));
        assert!(!blocked.is_hopeless(), "its devices are still there");
    }

    #[test]
    fn news_count_more_than_what_another_account_saw_before() {
        let seen = |who: &str, is_new| {
            let profile: ProfileId = who.parse().unwrap();
            let mut output = tab(Status::Playing, 0, 0);
            output.playback.profile = Some(profile.clone());
            Seen {
                profile,
                outputs: vec![output],
                is_new,
            }
        };
        let found = vec![seen("kids", false), seen("sam", true)];
        assert_eq!(who_sees(&found).into_values().next().unwrap().len(), 2);
        let (all, playing) = merged(found);
        let sam = "sam".parse().unwrap();
        let shown = all.into_values().next().unwrap().playback.profile;
        assert_eq!(shown.as_ref(), Some(&sam));
        assert_eq!(playing, [("tab".parse().unwrap(), sam)]);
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
