//! Plays on this computer. Soloist is told directly what it can do itself. For the rest Spotify is
//! asked, which knows this computer as one of its devices.

use std::num::NonZeroU16;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use otonari_core::{
    Action, Event, LocalPlayer, LocalStage, MediaKind, MediaList, MediaUri, Output, OutputId,
    PlayMode, Playback, ProfileId, Queue, Status, Volume,
};
use otonari_soloist::{Config, Soloist, SoloistError, View};
use otonari_spotify::{SpotifyError, Start};
use tokio::sync::Mutex as Gate;
use tokio::time::{sleep, timeout};

use crate::EngineError;
use crate::engine::{Engine, Shared, lock, now_ms};
use crate::play::NO_CROSSFADE;
use crate::start::Start as Preparing;

const NAME: &str = "This computer";
/// A volume is stored once it has stayed the same for this long.
const SAVE: Duration = Duration::from_secs(3);
/// From the command to the first sound.
const START: Duration = Duration::from_secs(5);
/// After a pause, music that was asked for before may still start for this long.
const LATE: Duration = Duration::from_secs(20);
/// Spotify needs a moment to notice a device that has just logged in.
const NOTICE: Duration = Duration::from_millis(1500);
const ATTEMPTS: usize = 3;
const MAX_QUEUE: usize = 50;
const NOTHING_PLAYS: EngineError = EngineError::Unsupported("nothing plays on this computer");

#[derive(Debug, Default)]
pub struct Local {
    /// `None` where nobody listens, such as on a server.
    config: Option<Config>,
    soloist: Mutex<Option<Soloist>>,
    switching: Gate<()>,
    /// The queue everybody was told about.
    queue: Mutex<Queue>,
}

impl Local {
    pub fn new(config: Option<Config>) -> Self {
        Self {
            config,
            ..Self::default()
        }
    }

    fn view(&self) -> Option<View> {
        lock(&self.soloist).as_ref().map(Soloist::view)
    }
}

impl Engine {
    /// Lets this computer play, or stops that. Installing and pairing Soloist is up to the user,
    /// and [`State::local`](otonari_core::State::local) tells what is missing.
    pub async fn play_here(&self, enabled: bool) -> Result<(), EngineError> {
        let shared = &self.shared;
        if shared.local.config.is_none() {
            return Err(EngineError::Unsupported("Otonari cannot play here"));
        }
        let _switching = shared.local.switching.lock().await;
        shared.change_settings(|settings| {
            settings.local.enabled = enabled;
            Ok(())
        })?;
        if enabled {
            shared.start_soloist();
        } else {
            shared.stop_soloist().await;
        }
        Ok(())
    }
}

impl Shared {
    /// Needs a Tokio runtime.
    pub fn start_soloist(self: &Arc<Self>) {
        let volume = self.settings().local.volume;
        {
            let mut soloist = lock(&self.local.soloist);
            if soloist.is_some() {
                return;
            }
            let Some(config) = self.local.config.clone() else {
                return;
            };
            let started = Soloist::start(config, volume);
            tokio::spawn(follow(Arc::downgrade(self), started.changes()));
            *soloist = Some(started);
        }
        self.tell_here(false);
    }

    pub async fn stop_soloist(&self) {
        let soloist = lock(&self.local.soloist).take();
        let Some(soloist) = soloist else { return };
        self.cancel_sleep_timer(&OutputId::Local);
        self.store_volume(soloist.view().volume);
        self.tell_here(false);
        soloist.close().await;
    }

    fn soloist(&self) -> Result<Soloist, EngineError> {
        let soloist = lock(&self.local.soloist).clone();
        soloist.ok_or(EngineError::UnknownOutput(OutputId::Local))
    }

    fn store_volume(&self, volume: Volume) {
        if self.settings().local.volume == volume {
            return;
        }
        let stored = self.change_settings(|settings| {
            settings.local.volume = volume;
            Ok(())
        });
        if let Err(error) = stored {
            let error = &error as &dyn std::error::Error;
            tracing::warn!(error, "cannot store the volume of this computer");
        }
    }

    /// Whether `device` is this computer, seen by Spotify.
    pub fn is_here(&self, device: &OutputId) -> bool {
        let here = self.local.view().and_then(|view| view.device);
        matches!(device, OutputId::Connect(device) if here.as_ref() == Some(device))
    }

    pub fn queue_here(&self) -> Result<Queue, EngineError> {
        Ok(self.soloist()?.view().queue)
    }

    /// Tells what has changed here. With `everything`, also what is as before: somebody may expect
    /// that a command changed it.
    pub fn tell_here(&self, everything: bool) {
        self.publish(|state| {
            let mut events = Vec::new();
            let view = self.local.view();
            let local = view.as_ref().map(|view| LocalPlayer {
                profile: self.listener_here(view),
                ..view.local.clone()
            });
            let local = self
                .local
                .config
                .as_ref()
                .map(|_| local.unwrap_or_default());
            if local.as_ref() != state.local() {
                events.push(Event::LocalChanged { local });
            }
            let view = view.filter(|view| view.local.stage == LocalStage::Ready);
            let old = state.outputs().get(&OutputId::Local);
            let queue = view.as_ref().map(|view| view.queue.clone());
            let queue = queue.unwrap_or_default();
            let mut told = lock(&self.local.queue);
            let has_new_queue = *told != queue;
            *told = queue;
            drop(told);
            if let Some(view) = view {
                let output = self.output_here(view);
                if everything || old != Some(&output) {
                    events.push(Event::OutputChanged { output });
                }
                if has_new_queue {
                    let output = OutputId::Local;
                    events.push(Event::QueueChanged { output });
                }
            } else if old.is_some() {
                let output = OutputId::Local;
                events.push(Event::OutputGone { output });
            }
            events
        });
    }

    fn output_here(&self, view: View) -> Output {
        let profile = self.listener_here(&view);
        let is_quiet = view.playback.item.is_none() && view.playback.status == Status::Stopped;
        Output {
            volume: view.volume,
            muted: view.muted,
            default_profile: self.settings().rooms.get(&OutputId::Local).cloned(),
            playback: Playback {
                profile: profile.filter(|_| !is_quiet),
                ..view.playback
            },
            ..Output::new(OutputId::Local, NAME)
        }
    }

    /// Whose account plays here. `None` when it is nobody's in this household, or not known.
    fn listener_here(&self, view: &View) -> Option<ProfileId> {
        if let Some(account) = &view.account {
            let settings = self.settings();
            let mut people = settings.people.iter();
            let person = people.find(|person| person.spotify_id.as_ref() == Some(account));
            return person.map(|person| person.id.clone());
        }
        // An account sees only its own devices.
        let devices = lock(&self.devices);
        match devices.get(view.device.as_ref()?).map(Vec::as_slice) {
            Some([only]) => Some(only.clone()),
            _ => None,
        }
    }

    /// Whose account music comes from when `wanted` asks for it. Only one account is paired, and
    /// never is it a guess that it is the right one.
    async fn player_here(
        &self,
        view: &View,
        wanted: Option<&ProfileId>,
    ) -> Result<Option<ProfileId>, EngineError> {
        let owner = self.settings().rooms.get(&OutputId::Local).cloned();
        let here = self.listener_here(view);
        let Some(wanted) = wanted.cloned().or(owner) else {
            return Ok(here);
        };
        if here.as_ref() == Some(&wanted) {
            return Ok(here);
        }
        let person = self.person(&wanted)?;
        if here.is_none() && view.account.is_none() {
            let spotify = self.spotify(&wanted)?;
            let devices = spotify.devices().await;
            let devices = devices.map_err(|error| self.failed(&wanted, &spotify, error))?;
            if devices.iter().any(|device| self.is_here(&device.id)) {
                return Ok(Some(wanted));
            }
        }
        Err(EngineError::OtherAccountHere(person.name))
    }

    /// To be called before anything can be heard here. The account stays the same meanwhile, and
    /// whoever changes a limit turns this computer down as well.
    async fn quiet_here(
        &self,
        soloist: &Soloist,
        listener: Option<&ProfileId>,
    ) -> Result<(), EngineError> {
        let _gate = self.enter_local().await;
        if let Some(limit) = self.limit_here(listener) {
            soloist.cap(limit).await?;
        }
        Ok(())
    }

    /// Turns this computer down if it is louder than allowed.
    pub async fn apply_limit_here(&self) -> Result<(), EngineError> {
        let Ok(soloist) = self.soloist() else {
            return Ok(());
        };
        let listener = self.listener_here(&soloist.view());
        match self.quiet_here(&soloist, listener.as_ref()).await {
            // It will be asked again before it plays.
            Err(EngineError::Soloist(SoloistError::NotReady)) => Ok(()),
            done => done,
        }
    }

    pub async fn on_local(self: &Arc<Self>, action: &Action) -> Result<(), EngineError> {
        let soloist = self.soloist()?;
        let view = soloist.view();
        let listener = self.listener_here(&view);
        match action {
            Action::Play {
                media,
                profile,
                mode: PlayMode::Now,
                ..
            } => {
                let preparing = self.starts.begin(&OutputId::Local);
                let player = self.player_here(&view, profile.as_ref()).await?;
                self.start_here(&soloist, media, player, preparing).await?;
            }
            Action::Play { media, profile, .. } => {
                let player = self.player_here(&view, profile.as_ref()).await?;
                self.queue_up_here(&soloist, media, player).await?;
            }
            Action::Resume => {
                let preparing = self.starts.begin(&OutputId::Local);
                self.quiet_here(&soloist, listener.as_ref()).await?;
                let start = start_directly(&soloist, None, &preparing);
                finish(start.await, &preparing, &soloist).await?;
            }
            Action::Pause => {
                self.starts.pause(&OutputId::Local);
                pause(&soloist).await?;
            }
            Action::SetVolume { volume } => {
                let _gate = self.enter_local().await;
                let volume = volume.capped(self.limit_here(listener.as_ref()));
                soloist.set_volume(volume).await?;
            }
            Action::SetMuted { muted } => {
                self.quiet_here(&soloist, listener.as_ref()).await?;
                soloist.set_muted(*muted).await?;
            }
            Action::StartSleepTimer { minutes } => self.sleep_here(soloist, *minutes),
            Action::CancelSleepTimer => self.cancel_sleep_timer(&OutputId::Local),
            Action::Join { .. } | Action::Leave => {
                return Err(EngineError::Unsupported("only Sonos rooms can be grouped"));
            }
            Action::SetCrossfade { .. } => return Err(EngineError::Unsupported(NO_CROSSFADE)),
            Action::PlayFromQueue { .. }
            | Action::RemoveFromQueue { .. }
            | Action::MoveInQueue { .. }
            | Action::ClearQueue => {
                return Err(EngineError::Unsupported(
                    "Spotify does not let other apps change the queue of this computer",
                ));
            }
            _ if !view.is_active => return Err(NOTHING_PLAYS),
            Action::Next => {
                self.quiet_here(&soloist, listener.as_ref()).await?;
                soloist.next().await?;
            }
            Action::Previous => {
                self.quiet_here(&soloist, listener.as_ref()).await?;
                soloist.previous().await?;
            }
            Action::Seek { position_ms } => soloist.seek(*position_ms).await?,
            Action::SetShuffle { shuffle } => soloist.set_shuffle(*shuffle).await?,
            Action::SetRepeat { repeat } => soloist.set_repeat(*repeat).await?,
        }
        Ok(())
    }

    async fn start_here(
        &self,
        soloist: &Soloist,
        media: &MediaList,
        player: Option<ProfileId>,
        preparing: Preparing,
    ) -> Result<(), EngineError> {
        let one = match media.as_slice() {
            [one] => Some(one),
            _ => None,
        };
        let direct = one.filter(|one| starts_directly(one.kind()));
        // Whether Soloist also plays what it is told while another device is in use is not
        // documented. Spotify moves the music here first.
        let logged_in = player.clone();
        let logged_in = logged_in.filter(|player| self.spotify(player).is_ok());
        if let Some(media) = direct.filter(|_| soloist.view().is_active || logged_in.is_none()) {
            self.quiet_here(soloist, player.as_ref()).await?;
            let start = start_directly(soloist, Some(media.clone()), &preparing);
            return finish(start.await, &preparing, soloist).await;
        }
        let player = logged_in.ok_or(EngineError::NoProfile)?;
        let collection = one.filter(|one| !is_playable(one.kind()));
        let tracks = match collection {
            Some(_) => None,
            None => Some(self.expand(media, &player, is_playable).await?),
        };
        let tracks = tracks.as_ref().map_or(&[][..], MediaList::as_slice);
        let start = collection.map_or(Start::Tracks(tracks), Start::Collection);
        self.quiet_here(soloist, Some(&player)).await?;
        let start = self.start_through_spotify(soloist, &player, start, &preparing);
        finish(start.await, &preparing, soloist).await
    }

    async fn start_through_spotify(
        &self,
        soloist: &Soloist,
        player: &ProfileId,
        start: Start<'_>,
        preparing: &Preparing,
    ) -> Result<Heard, EngineError> {
        let asked = now_ms();
        if !self.ask_spotify(soloist, player, start, preparing).await? {
            return Ok(Heard::Never);
        }
        Ok(heard(soloist, asked).await)
    }

    /// Tells whether it was asked: somebody may have paused it meanwhile.
    async fn ask_spotify(
        &self,
        soloist: &Soloist,
        player: &ProfileId,
        start: Start<'_>,
        preparing: &Preparing,
    ) -> Result<bool, EngineError> {
        let spotify = self.spotify(player)?;
        let device = soloist.view().device.ok_or(SoloistError::NotReady)?;
        let mut attempts = 1..ATTEMPTS;
        while preparing.is_wanted() {
            match spotify.start(&device, start).await {
                Err(SpotifyError::Refused { status: 404, .. }) if attempts.next().is_some() => {
                    sleep(NOTICE).await;
                }
                Err(error) => return Err(self.failed(player, &spotify, error)),
                Ok(()) => return Ok(true),
            }
        }
        Ok(false)
    }

    async fn queue_up_here(
        &self,
        soloist: &Soloist,
        media: &MediaList,
        player: Option<ProfileId>,
    ) -> Result<(), EngineError> {
        if !soloist.view().is_active {
            return Err(NOTHING_PLAYS);
        }
        let player = player.ok_or(EngineError::NoProfile)?;
        let tracks = self.expand(media, &player, is_playable).await?;
        let tracks = tracks.as_slice();
        if tracks.len() > MAX_QUEUE {
            return Err(EngineError::Unsupported(
                "this computer takes at most 50 tracks for its queue",
            ));
        }
        if tracks.iter().any(|one| one.kind() != MediaKind::Track) {
            return Err(EngineError::Unsupported(
                "this computer takes only songs for its queue",
            ));
        }
        let before = soloist.view().queue;
        for track in tracks {
            soloist.enqueue(track.clone()).await?;
        }
        // Whoever added something looks at the queue next.
        soloist.until(NOTICE, |view| view.queue != before).await;
        Ok(())
    }

    fn sleep_here(self: &Arc<Self>, soloist: Soloist, minutes: NonZeroU16) {
        let shared = Arc::downgrade(self);
        self.start_sleep_timer(&OutputId::Local, None, minutes, async move {
            if let Some(shared) = shared.upgrade() {
                shared.starts.pause(&OutputId::Local);
            }
            if let Err(error) = pause(&soloist).await {
                let error = &error as &dyn std::error::Error;
                tracing::warn!(error, "the sleep timer could not pause this computer");
            }
        });
    }
}

const fn is_playable(kind: MediaKind) -> bool {
    matches!(kind, MediaKind::Track | MediaKind::Episode)
}

/// What Soloist starts by itself.
const fn starts_directly(kind: MediaKind) -> bool {
    is_playable(kind) || matches!(kind, MediaKind::Album | MediaKind::Playlist)
}

fn plays(view: &View) -> bool {
    view.is_active && matches!(view.playback.status, Status::Playing | Status::Loading)
}

/// Plays what was started at `asked`, and not what was on before.
fn started(asked: u64) -> impl Fn(&View) -> bool {
    move |view| plays(view) && view.playback.measured_at_ms >= asked
}

/// Whether music that was asked for plays by now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Heard {
    Yes,
    NotYet,
    /// Somebody paused it before it was asked for.
    Never,
}

async fn heard(soloist: &Soloist, asked: u64) -> Heard {
    if soloist.until(START, started(asked)).await {
        Heard::Yes
    } else {
        Heard::NotYet
    }
}

/// Plays `media`, or goes on with what played last.
async fn start_directly(
    soloist: &Soloist,
    media: Option<MediaUri>,
    preparing: &Preparing,
) -> Result<Heard, EngineError> {
    let asked = now_ms();
    if !preparing.is_wanted() {
        return Ok(Heard::Never);
    }
    if !soloist.view().is_active {
        soloist.activate().await?;
    }
    if preparing.is_wanted() {
        soloist.play(media).await?;
    }
    Ok(heard(soloist, asked).await)
}

/// Pauses what has just started if nobody wants it any more, also when it starts late or seemed to
/// have failed.
async fn finish(
    start: Result<Heard, EngineError>,
    preparing: &Preparing,
    soloist: &Soloist,
) -> Result<(), EngineError> {
    if preparing.is_wanted() {
        return start.map(drop);
    }
    let paused = pause(soloist).await;
    if !matches!(start, Ok(Heard::Yes | Heard::Never)) {
        let (preparing, soloist) = (preparing.also(), soloist.clone());
        tokio::spawn(async move {
            let decided = |view: &View| preparing.is_wanted() || plays(view);
            if soloist.until(LATE, decided).await
                && !preparing.is_wanted()
                && let Err(error) = pause(&soloist).await
            {
                let error = &error as &dyn std::error::Error;
                tracing::warn!(error, "cannot pause what started late");
            }
        });
    }
    start.and(paused)
}

async fn pause(soloist: &Soloist) -> Result<(), EngineError> {
    if plays(&soloist.view()) {
        soloist.pause().await?;
        soloist.until(START, |view| !plays(view)).await;
    }
    Ok(())
}

/// Passes on what Soloist does, until it is stopped.
async fn follow(shared: Weak<Shared>, mut views: tokio::sync::watch::Receiver<View>) {
    // For whom the limit was made sure of last.
    let mut checked = None;
    loop {
        let view = views.borrow_and_update().clone();
        let is_stored = {
            let Some(shared) = shared.upgrade() else {
                return;
            };
            shared.tell_here(false);
            let is_ready = view.local.stage == LocalStage::Ready;
            let now = is_ready.then(|| (shared.listener_here(&view), view.is_active));
            if now != checked {
                match shared.apply_limit_here().await {
                    Ok(()) => checked = now,
                    Err(error) => {
                        let error = &error as &dyn std::error::Error;
                        tracing::warn!(error, "cannot turn down this computer");
                    }
                }
            }
            shared.settings().local.volume == view.volume
        };
        let changed = if is_stored {
            Ok(views.changed().await)
        } else {
            timeout(SAVE, views.changed()).await
        };
        match changed {
            Ok(Ok(())) => {}
            Ok(Err(_)) => return,
            Err(_) => {
                if let Some(shared) = shared.upgrade() {
                    shared.store_volume(view.volume);
                }
            }
        }
    }
}
