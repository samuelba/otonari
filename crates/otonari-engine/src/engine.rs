//! The state, who is told about it, and what runs in the background.

use std::collections::BTreeMap;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::num::NonZeroU16;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use std::time::{SystemTime, UNIX_EPOCH};

use otonari_core::{DeviceId, Event, Output, OutputId, Playback, ProfileId, Searches, State};
use otonari_sonos::monitor::{self, Changed, Timing, Update};
use otonari_sonos::{Network, Speaker};
use otonari_spotify::quota::UsedUp;
use otonari_spotify::{Endpoints, Quota, Spotify, SpotifyError};
use tokio::sync::{Notify, broadcast, mpsc, watch};
use tokio::task::{AbortHandle, JoinHandle};
use tokio::time::{Instant, timeout};

use crate::cache::Cache;
use crate::limit::Limits;
use crate::local::Local;
use crate::logins::Logins;
use crate::pace::{Growing, Pace};
use crate::settings::{Person, SonosSettings};
use crate::start::Starts;
use crate::{EngineError, Settings, Store, connect, sonos};

/// A client that falls further behind asks for a new snapshot.
const BACKLOG: usize = 256;
const PICTURE_TIMEOUT: Duration = Duration::from_secs(10);
/// Spotify may be slow, or not there.
const LONGEST_LOOK: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub struct Config {
    pub store: Store,
    /// Where Spotify is. Only tests change it.
    pub spotify: Endpoints,
    pub sonos: Timing,
    /// To play on this computer. `None` where nobody listens, such as on a server.
    pub local: Option<otonari_soloist::Config>,
    pub pace: Pace,
    /// Where the speakers are, instead of what the settings say.
    pub network: Option<SonosSettings>,
    /// Where covers and lists are kept. Everything in there may be deleted. `None` keeps none.
    pub cache: Option<PathBuf>,
}

impl Config {
    pub fn new(store: Store) -> Self {
        Self {
            store,
            spotify: Endpoints::default(),
            sonos: Timing::default(),
            local: None,
            pace: Pace::default(),
            network: None,
            cache: None,
        }
    }
}

/// Clones share everything. The background work ends with the last one.
#[derive(Debug, Clone)]
pub struct Engine {
    pub(crate) shared: Arc<Shared>,
    background: Arc<Background>,
}

#[derive(Debug)]
struct Background {
    sonos: Mutex<Option<JoinHandle<()>>>,
    others: Vec<JoinHandle<()>>,
}

impl Drop for Background {
    fn drop(&mut self) {
        // Following Sonos ends by itself without the others.
        self.others.iter().for_each(JoinHandle::abort);
    }
}

/// Locks are taken in this order: `searches`, `state`, `settings`, `logins`, and any other one
/// last.
#[derive(Debug)]
pub(crate) struct Shared {
    pub store: Store,
    pub cache: Cache,
    pub endpoints: Endpoints,
    pub http: reqwest::Client,
    /// Follows no redirects, so that it only talks to hosts that were checked.
    pub pictures: reqwest::Client,
    network: Network,
    /// As saved. Everybody else reads those in `state`.
    pub searches: Mutex<Searches>,
    state: Mutex<State>,
    settings: Mutex<Settings>,
    pub logins: Mutex<Logins>,
    pub quota: Quota,
    events: broadcast::Sender<Event>,
    speakers: Mutex<BTreeMap<DeviceId, Speaker>>,
    /// Which accounts see a Connect device.
    pub devices: Mutex<BTreeMap<DeviceId, Vec<ProfileId>>>,
    pub limits: Limits,
    pub starts: Arc<Starts>,
    pub pace: Pace,
    pub growing: Growing,
    pub local: Local,
    sleep_timers: Mutex<BTreeMap<OutputId, SleepTimer>>,
    /// Asks for news about Connect devices.
    pub look: Notify,
    /// When the last finished look at them had started.
    pub looked: watch::Sender<Option<Instant>>,
    /// Asks for news about Sonos rooms.
    changed: mpsc::UnboundedSender<Changed>,
}

/// Runs until dropped.
#[derive(Debug)]
struct SleepTimer {
    profile: Option<ProfileId>,
    task: AbortHandle,
}

impl Drop for SleepTimer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Engine {
    /// Loads what is stored and starts to follow the household. Needs a Tokio runtime.
    pub fn start(config: Config) -> Result<Self, EngineError> {
        let settings = config.store.settings()?;
        let network = Network::new().map_err(SpotifyError::from)?;
        let pictures = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(PICTURE_TIMEOUT)
            .build()
            .map_err(SpotifyError::from)?;
        let place = config.network.unwrap_or_else(|| settings.sonos.clone());
        let household = monitor::Config {
            seeds: place.speakers,
            event_port: place.event_port,
            event_address: place.event_address,
            timing: config.sonos,
        };
        // Without it, Spotify only has to refuse once more.
        let used_up = config.store.used_up().unwrap_or_else(|error| {
            let error = &error as &dyn std::error::Error;
            tracing::warn!(error, "cannot read what Spotify refuses");
            UsedUp::default()
        });
        // Music matters more than them.
        let searches = config.store.searches().unwrap_or_else(|error| {
            let error = &error as &dyn std::error::Error;
            tracing::warn!(error, "cannot read earlier searches");
            Searches::default()
        });
        let (changed, changes) = mpsc::unbounded_channel();
        let shared = Arc::new(Shared {
            changed,
            store: config.store,
            cache: Cache::new(config.cache),
            endpoints: config.spotify,
            http: reqwest::Client::new(),
            pictures,
            network: network.clone(),
            searches: Mutex::new(searches.clone()),
            state: Mutex::default(),
            settings: Mutex::new(settings),
            logins: Mutex::default(),
            quota: Quota::new(used_up),
            events: broadcast::Sender::new(BACKLOG),
            speakers: Mutex::default(),
            devices: Mutex::default(),
            limits: Limits::default(),
            starts: Arc::default(),
            pace: config.pace,
            growing: Growing::default(),
            local: Local::new(config.local),
            sleep_timers: Mutex::default(),
            look: Notify::new(),
            looked: watch::Sender::new(None),
        });
        shared.log_everybody_in();
        shared.publish_profiles();
        shared.publish(|_| vec![Event::SearchesChanged { searches }]);
        if shared.settings().local.enabled {
            shared.start_soloist();
        }
        let (sender, updates) = mpsc::channel(64);
        let sonos = tokio::spawn(monitor::run(network, household, sender, changes));
        let others = vec![
            tokio::spawn(shared.clone().follow_sonos(updates)),
            tokio::spawn(connect::follow(shared.clone())),
            tokio::spawn(save_used_up(shared.store.clone(), shared.quota.changes())),
            tokio::spawn(shared.cache.clone().tidy()),
        ];
        Ok(Self {
            shared,
            background: Arc::new(Background {
                sonos: Mutex::new(Some(sonos)),
                others,
            }),
        })
    }

    /// Everything as it is now, and every event after that.
    pub fn subscribe(&self) -> (Event, broadcast::Receiver<Event>) {
        let state = self.shared.state();
        let events = self.shared.events.subscribe();
        self.shared.look.notify_one();
        (state.snapshot(now_ms()), events)
    }

    /// Every event from now on.
    pub fn events(&self) -> broadcast::Receiver<Event> {
        self.shared.events.subscribe()
    }

    /// Waits a moment for the Connect devices. Nobody asks for them while there is no listener.
    pub async fn find_devices(&self) {
        let _listener = self.events();
        let now = Instant::now();
        self.shared.look.notify_one();
        self.looked_since(now).await;
    }

    /// Waits until Spotify was asked about Connect devices after `time`, which happens after every
    /// command for one. `false` when that takes too long.
    pub async fn looked_since(&self, time: Instant) -> bool {
        let mut looked = self.shared.looked.subscribe();
        let is_new = looked.wait_for(|started| started.is_some_and(|started| started >= time));
        matches!(timeout(LONGEST_LOOK, is_new).await, Ok(Ok(_)))
    }

    /// Asks a Sonos room how it is right now. All others tell by themselves.
    pub async fn look_at(&self, output: &OutputId) -> Result<(), EngineError> {
        let leader = self.shared.leader(output)?.id;
        let rooms = [&leader, output].map(|output| match output {
            OutputId::Sonos(room) => Some(room),
            _ => None,
        });
        let is_alone = leader == *output;
        for room in rooms.into_iter().flatten().skip(usize::from(is_alone)) {
            let updates = self.shared.speaker(room)?.look(room.clone()).await?;
            for update in updates {
                let settings = self.shared.settings().clone();
                self.shared
                    .publish(|state| sonos::events(state, &settings, update, now_ms()));
            }
        }
        Ok(())
    }

    /// Stops playing on this computer, and tells the speakers that nobody listens any more. Otherwise they keep trying for minutes, which
    /// holds up their events for everybody else.
    pub async fn close(&self) {
        self.background.others.iter().for_each(JoinHandle::abort);
        self.shared.starts.end_all_turns();
        let sonos = lock(&self.background.sonos).take();
        let sonos = async {
            if let Some(sonos) = sonos {
                let _ = sonos.await;
            }
        };
        tokio::join!(sonos, self.shared.stop_soloist());
    }

    pub fn state(&self) -> State {
        self.shared.state().clone()
    }

    pub fn settings(&self) -> Settings {
        self.shared.settings().clone()
    }

    /// The Spotify account of `profile`, to search and to read its library.
    pub fn spotify(&self, profile: &ProfileId) -> Result<Spotify, EngineError> {
        self.shared.spotify(profile)
    }
}

impl Shared {
    pub fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    pub fn settings(&self) -> MutexGuard<'_, Settings> {
        lock(&self.settings)
    }

    /// Changes the state and tells everybody, in the same order.
    pub fn publish(&self, events: impl FnOnce(&State) -> Vec<Event>) {
        let mut state = self.state();
        for event in events(&state) {
            *state = std::mem::take(&mut *state).apply(event.clone());
            // Fails only when nobody listens.
            let _ = self.events.send(event);
        }
    }

    /// Forgets which song did not play before the command that began at `start_ms`, because something
    /// else is heard now.
    pub fn forget_trouble(&self, output: &OutputId, start_ms: u64) {
        self.publish(|state| {
            let old = state.outputs().get(output).filter(|output| {
                let trouble = output.playback.trouble.as_ref();
                trouble.is_some_and(|trouble| trouble.since_ms <= start_ms)
            });
            let forgotten = old.map(|output| Event::PlaybackChanged {
                output: output.id.clone(),
                playback: Playback {
                    trouble: None,
                    ..output.playback.clone()
                },
            });
            forgotten.into_iter().collect()
        });
    }

    /// Has the rooms asked about what a command did.
    pub fn has_changed(&self, changed: Changed) {
        // Fails only when the engine is closing.
        let _ = self.changed.send(changed);
    }

    pub fn has_listeners(&self) -> bool {
        self.events.receiver_count() > 0
    }

    pub fn person(&self, id: &ProfileId) -> Result<Person, EngineError> {
        let settings = self.settings();
        let person = settings.person(id).cloned();
        person.ok_or_else(|| EngineError::UnknownProfile(id.clone()))
    }

    pub fn spotify(&self, profile: &ProfileId) -> Result<Spotify, EngineError> {
        let person = self.person(profile)?;
        let spotify = lock(&self.logins).get(profile);
        spotify.ok_or(EngineError::NotLoggedIn(person.name))
    }

    /// Everybody who is logged in.
    pub fn accounts(&self) -> Vec<(ProfileId, Spotify)> {
        lock(&self.logins).all()
    }

    pub fn speaker(&self, room: &DeviceId) -> Result<Speaker, EngineError> {
        lock(&self.speakers)
            .get(room)
            .cloned()
            .ok_or_else(|| EngineError::UnknownOutput(OutputId::Sonos(room.clone())))
    }

    pub fn any_speaker(&self) -> Option<Speaker> {
        lock(&self.speakers).values().next().cloned()
    }

    pub fn is_speaker(&self, url: &reqwest::Url) -> bool {
        let host: Option<IpAddr> = url.host_str().and_then(|host| host.parse().ok());
        let address = host.zip(url.port_or_known_default());
        let speakers = lock(&self.speakers);
        let mut addresses = speakers.values().map(Speaker::address);
        url.scheme() == "http"
            && address.is_some_and(|one| addresses.any(|it| it == SocketAddr::from(one)))
    }

    /// Saves changed settings, and applies them only if that worked.
    pub fn change_settings<T>(
        &self,
        change: impl FnOnce(&mut Settings) -> Result<T, EngineError>,
    ) -> Result<T, EngineError> {
        let mut settings = self.settings();
        let mut new = settings.clone();
        let result = change(&mut new)?;
        self.store.save_settings(&new)?;
        *settings = new;
        drop(settings);
        self.publish_profiles();
        Ok(result)
    }

    pub fn publish_profiles(&self) {
        self.publish(|state| {
            let settings = self.settings();
            let until = lock(&self.logins).until();
            let rooms = state.outputs().values().filter_map(|output| {
                let default_profile = settings.rooms.get(&output.id).cloned();
                (default_profile != output.default_profile).then(|| Event::OutputChanged {
                    output: Output {
                        default_profile,
                        ..output.clone()
                    },
                })
            });
            let mut events: Vec<_> = rooms.collect();
            let mut profiles: Vec<_> = settings
                .people
                .iter()
                .map(|person| person.profile(until.get(&person.id).copied()))
                .collect();
            profiles.sort_by(|a, b| a.id.cmp(&b.id));
            if !profiles.iter().eq(state.profiles().values()) {
                events.push(Event::ProfilesChanged { profiles });
            }
            events
        });
        self.tell_here(false);
    }

    /// Has `pause` done after `minutes`, unless `profile` logs out before.
    pub fn start_sleep_timer(
        &self,
        output: &OutputId,
        profile: Option<ProfileId>,
        minutes: NonZeroU16,
        pause: impl Future<Output = ()> + Send + 'static,
    ) {
        let task = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(u64::from(minutes.get()) * 60)).await;
            pause.await;
        });
        let task = task.abort_handle();
        lock(&self.sleep_timers).insert(output.clone(), SleepTimer { profile, task });
    }

    pub fn cancel_sleep_timer(&self, output: &OutputId) {
        lock(&self.sleep_timers).remove(output);
    }

    pub fn cancel_sleep_timers_of(&self, profile: &ProfileId) {
        lock(&self.sleep_timers).retain(|_, timer| timer.profile.as_ref() != Some(profile));
    }

    async fn follow_sonos(self: Arc<Self>, mut updates: mpsc::Receiver<Update>) {
        while let Some(update) = updates.recv().await {
            if let Update::Rooms(rooms) = &update {
                let mut speakers = lock(&self.speakers);
                let old = std::mem::take(&mut *speakers);
                *speakers = rooms
                    .iter()
                    .map(|room| {
                        // Keeps the speaker, because its clones share the lock on the queue.
                        let known = old.get(&room.uuid).cloned();
                        let speaker = known
                            .filter(|speaker| speaker.address() == room.address)
                            .unwrap_or_else(|| Speaker::new(self.network.clone(), room.address));
                        (room.uuid.clone(), speaker)
                    })
                    .collect();
            }
            self.publish(|state| sonos::events(state, &self.settings(), update, now_ms()));
        }
    }
}

async fn save_used_up(store: Store, mut changes: watch::Receiver<UsedUp>) {
    while changes.changed().await.is_ok() {
        let used_up = changes.borrow_and_update().clone();
        if let Err(error) = store.save_used_up(&used_up) {
            let error = &error as &dyn std::error::Error;
            tracing::warn!(error, "cannot save what Spotify refuses");
        }
    }
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn now_ms() -> u64 {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
}
