//! Otonari's window.

mod art;
mod icon;
mod prefs;
mod settings;
mod shelf;
mod style;
mod update;
mod view;
mod widget;

#[cfg(test)]
mod preview;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use iced::keyboard;
use iced::{Size, Subscription, Task, Theme, window};
use otonari_core::{
    Action, Answer, Entry, Event, Item, MediaUri, Output, OutputId, PlayMode, ProfileId, Queue,
    SearchResults, State, Status, Volume,
};
use otonari_design::Scheme;
use tokio::sync::watch;

use crate::desktop::mpris::{Control, Shown};
use crate::desktop::{appearance, mpris};
use crate::link::Link;
use art::Covers;
use prefs::Prefs;
use settings::{Setting, Setup};
use shelf::{Shelf, Shelves};
use style::Look;

const SEARCH: &str = "search";
const CONTENT: &str = "content";
const MIN_SIZE: Size = Size::new(360.0, 560.0);

pub fn run(link: Link, prefs: PathBuf) -> iced::Result {
    let loaded = Prefs::load(&prefs);
    let size = Size::new(loaded.width, loaded.height).max(MIN_SIZE);
    let boot = move || {
        let app = App::new(link.clone(), Prefs::load(&prefs), Some(prefs.clone()));
        let start = app.start();
        (app, start)
    };
    iced::application(boot, App::update, App::view)
        .title(App::title)
        .theme(App::theme)
        .subscription(App::subscription)
        .antialiasing(true)
        .window(window::Settings {
            size,
            min_size: Some(MIN_SIZE),
            // The window closes itself once its size is saved.
            exit_on_close_request: false,
            platform_specific: window::settings::PlatformSpecific {
                application_id: crate::APP_ID.to_owned(),
                ..Default::default()
            },
            ..window::Settings::default()
        })
        .run()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Page {
    Home,
    Search,
    Library(Shelf),
    /// An album, a playlist or an artist.
    Open(Entry),
    Rooms,
    Queue,
    Playing,
    Settings,
}

#[derive(Debug, Clone)]
pub enum Message {
    Told(Event),
    Go(Page),
    Back,
    /// Shows the library of somebody else.
    View(ProfileId),
    /// Plays in this room from now on.
    Choose(OutputId),
    Loaded(ProfileId, Shelf, u32, Result<Answer, String>),
    More(Shelf),
    Search(String),
    /// The text has not changed for a moment.
    SearchNow(u64),
    Found(u64, Result<Answer, String>),
    Play(Vec<MediaUri>, PlayMode),
    PlayAll(Shelf),
    /// Plays the tracks of a list from this one on.
    PlayFrom(Shelf, usize),
    Do(OutputId, Action),
    /// The text says what happened when it is not obvious.
    Done(u64, Result<Option<String>, String>),
    VolumeMoved(OutputId, f32),
    VolumeSent(OutputId, Result<(), String>),
    Seeking(f32),
    /// The pointer let go, wherever it is.
    Released,
    QueueLoaded(OutputId, Result<Queue, String>),
    Hearts(ProfileId, MediaUri, Result<Answer, String>),
    Heart(MediaUri, bool),
    Hearted(Result<(), String>),
    /// Gathered from a list that is longer than what is shown, for the wish with this number.
    Gathered(u64, Place, Result<Vec<MediaUri>, String>),
    PlayPause,
    Cover(art::Key, Option<art::Picture>),
    /// Shows or hides what else a room can do.
    Expand(OutputId),
    Set(Setting),
    System(Scheme),
    Desktop(Control),
    Key(keyboard::Event),
    Resized(Size),
    Tick,
    DismissToast,
    Close,
}

/// A volume that is being changed. It is sent again only when the speaker has answered, so that a
/// slow one is not flooded.
#[derive(Debug, Clone, Copy)]
struct Turning {
    value: f32,
    sent: Option<Volume>,
    busy: bool,
    held: bool,
    since: Instant,
}

/// Where music plays and from whose account, as chosen when it was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    output: OutputId,
    /// `None` leaves it to the room, when it belongs to somebody.
    profile: Option<ProfileId>,
}

/// A jump within a track that is being chosen.
#[derive(Debug, Clone)]
struct Seek {
    room: OutputId,
    track: Option<MediaUri>,
    position: f32,
}

/// The room in the player while none is chosen. New music never plays there on its own.
#[derive(Debug, Default)]
struct Followed {
    room: Option<OutputId>,
    /// Somebody used it, so it stays when it pauses.
    is_used: bool,
}

#[derive(Debug, Default)]
struct Search {
    text: String,
    /// Counts changes, so that late answers are told apart.
    generation: u64,
    results: Option<SearchResults>,
    loading: bool,
    error: Option<String>,
}

#[derive(Debug, Clone)]
struct Toast {
    text: String,
    until: Instant,
}

/// What a command will do to a room. What the room reports meanwhile is older.
#[derive(Debug, Clone, Copy)]
struct Pressed {
    command: u64,
    shown: Status,
    reported: Status,
}

pub struct App {
    link: Link,
    prefs: Prefs,
    path: Option<PathBuf>,
    system: Option<Scheme>,
    look: Look,
    theme: Theme,
    size: Size,
    state: State,
    /// Before the first answer nothing is known, and nothing is missing either.
    connected: bool,
    page: Page,
    history: Vec<Page>,
    shelves: Shelves,
    search: Search,
    covers: Covers,
    turning: BTreeMap<OutputId, Turning>,
    /// The room whose volume is under the pointer. Another one may take its place on the screen.
    dragging: Option<OutputId>,
    seeking: Option<Seek>,
    followed: Followed,
    /// Rooms that were told to play or pause, until they have done it.
    pressed: BTreeMap<OutputId, Pressed>,
    commands: u64,
    /// Counts what was asked to play, so that a list that took long does not replace later music.
    wish: u64,
    queue: Option<(OutputId, Result<Queue, String>)>,
    /// Whether the viewer has saved a track.
    heart: Option<(ProfileId, MediaUri, bool)>,
    expanded: Option<OutputId>,
    setup: Setup,
    toast: Option<Toast>,
    shown: watch::Sender<Shown>,
}

impl std::fmt::Debug for App {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut app = f.debug_struct("App");
        app.field("page", &self.page).finish_non_exhaustive()
    }
}

/// A control that disappears under the pointer does not notice that it was let go.
#[allow(clippy::needless_pass_by_value)] // what `listen_with` expects
fn released(event: iced::Event, _: iced::event::Status, _: window::Id) -> Option<Message> {
    use iced::{mouse, touch};
    let is_over = matches!(
        event,
        iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
            | iced::Event::Touch(
                touch::Event::FingerLifted { .. } | touch::Event::FingerLost { .. }
            )
    );
    is_over.then_some(Message::Released)
}

/// Waits until the session ends, or somebody stops the program in a terminal.
async fn asked_to_stop() {
    use tokio::signal::unix::{SignalKind, signal};
    let (Ok(mut end), Ok(mut interrupt)) = (
        signal(SignalKind::terminate()),
        signal(SignalKind::interrupt()),
    ) else {
        return std::future::pending().await;
    };
    tokio::select! {
        _ = end.recv() => {}
        _ = interrupt.recv() => {}
    }
}

pub fn now_ms() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    u64::try_from(now.unwrap_or_default().as_millis()).unwrap_or(u64::MAX)
}

impl App {
    fn new(link: Link, prefs: Prefs, path: Option<PathBuf>) -> Self {
        let look = Look::of(prefs.appearance.scheme(None));
        let mut setup = Setup::new(&link.settings());
        setup.open &= !prefs.welcomed;
        Self {
            size: Size::new(prefs.width, prefs.height),
            link,
            prefs,
            path,
            system: None,
            look,
            theme: look.theme(),
            state: State::default(),
            connected: false,
            page: Page::Home,
            history: Vec::new(),
            shelves: Shelves::default(),
            search: Search::default(),
            covers: Covers::default(),
            turning: BTreeMap::new(),
            dragging: None,
            seeking: None,
            followed: Followed::default(),
            pressed: BTreeMap::new(),
            commands: 0,
            wish: 0,
            queue: None,
            heart: None,
            expanded: None,
            setup,
            toast: None,
            shown: watch::Sender::new(Shown::default()),
        }
    }

    fn start(&self) -> Task<Message> {
        Task::batch([
            Task::run(self.link.clone().events(), Message::Told),
            Task::run(mpris::serve(self.shown.subscribe()), Message::Desktop),
            Task::perform(asked_to_stop(), |()| Message::Close),
        ])
    }

    fn title(&self) -> String {
        let playing = self
            .leader()
            .filter(|room| room.playback.status == Status::Playing);
        match playing.and_then(|room| room.playback.item.as_ref()) {
            Some(item) => format!("{} · {}", item.title, item.artist),
            None => "Otonari".into(),
        }
    }

    fn theme(&self) -> Theme {
        self.theme.clone()
    }

    fn subscription(&self) -> Subscription<Message> {
        let moving = self.toast.is_some()
            || !self.turning.is_empty()
            || self
                .leader()
                .is_some_and(|room| room.playback.status == Status::Playing);
        Subscription::batch([
            Subscription::run(appearance::changes).map(Message::System),
            keyboard::listen().map(Message::Key),
            window::resize_events().map(|(_, size)| Message::Resized(size)),
            window::close_requests().map(|_| Message::Close),
            iced::event::listen_with(released),
            if moving {
                iced::time::every(Duration::from_millis(500)).map(|_| Message::Tick)
            } else {
                Subscription::none()
            },
        ])
    }

    /// Whose library is shown: who was chosen, or the first who is logged in.
    fn viewer(&self) -> Option<&ProfileId> {
        let profiles = self.state.profiles();
        let logged_in = |id: &&ProfileId| profiles.get(*id).is_some_and(|one| one.has_spotify);
        let chosen = self.prefs.viewer.as_ref().filter(logged_in);
        chosen.or_else(|| profiles.keys().find(logged_in))
    }

    /// Everything music can play on, by name.
    fn outputs(&self) -> Vec<&Output> {
        let mut outputs: Vec<_> = self.state.outputs().values().collect();
        outputs.sort_by_key(|output| output.name.to_lowercase());
        outputs
    }

    /// Where new music plays: the chosen room. Never a guess, not even when there is only one: the
    /// others may just not be found yet, and a wrong one wakes somebody up.
    fn target(&self) -> Option<&Output> {
        self.state.outputs().get(self.prefs.output.as_ref()?)
    }

    /// What the player shows: the [`target`](Self::target), or while there is none, a room where
    /// something plays.
    fn output(&self) -> Option<&Output> {
        let followed = || self.state.outputs().get(self.followed.room.as_ref()?);
        self.target().or_else(followed)
    }

    /// Moves the player to where something plays, if it has nothing to show. Not while the pointer
    /// holds one of its controls.
    fn follow(&mut self) {
        if self.dragging.is_some() || self.seeking.is_some() {
            return;
        }
        let plays =
            |output: &Output| matches!(output.playback.status, Status::Playing | Status::Loading);
        let room = self.followed.room.as_ref();
        let room = room.and_then(|room| self.state.leader(room));
        if room.is_some_and(|room| self.followed.is_used || plays(room)) {
            return;
        }
        let playing = self.outputs().into_iter().find(|output| plays(output));
        self.followed = Followed {
            room: playing.map(|output| output.id.clone()),
            is_used: false,
        };
    }

    fn place(&self) -> Option<Place> {
        let output = self.target()?;
        let rooms = [Some(output), self.state.leader(&output.id)];
        let mut rooms = rooms.into_iter().flatten();
        let has_owner = rooms.any(|room| room.default_profile.is_some());
        Some(Place {
            output: output.id.clone(),
            profile: self.viewer().filter(|_| !has_owner).cloned(),
        })
    }

    /// Where the pointer wants to go in the current track.
    fn sought(&self) -> Option<f32> {
        let seek = self.seeking.as_ref()?;
        let leader = self.leader()?;
        let track = leader.playback.item.as_ref();
        let track = track.and_then(|item| item.uri.as_ref());
        (seek.room == leader.id && seek.track.as_ref() == track).then_some(seek.position)
    }

    /// The room that decides what is heard at [`output`](Self::output).
    fn leader(&self) -> Option<&Output> {
        self.state.leader(&self.output()?.id)
    }

    fn item(&self) -> Option<&Item> {
        self.leader()?.playback.item.as_ref()
    }

    /// `room` and everything that plays along, the leader first.
    fn group(&self, leader: &OutputId) -> Vec<&Output> {
        let first = self.state.outputs().get(leader).into_iter();
        let others = self.outputs().into_iter().filter(|output| {
            output.id != *leader
                && self
                    .state
                    .leader(&output.id)
                    .is_some_and(|it| it.id == *leader)
        });
        first.chain(others).collect()
    }

    fn volume(&self, output: &Output) -> f32 {
        let turning = self.turning.get(&output.id).map(|turning| turning.value);
        turning.unwrap_or_else(|| f32::from(output.volume.percent()))
    }

    fn shelf(&self, shelf: &Shelf) -> Option<&shelf::List> {
        self.shelves.get(self.viewer(), shelf)
    }

    fn is_playing(&self, uri: Option<&MediaUri>) -> bool {
        let item = self.item().and_then(|item| item.uri.as_ref());
        uri.is_some() && item == uri
    }

    fn say(&mut self, text: impl Into<String>) {
        self.toast = Some(Toast {
            text: text.into(),
            until: Instant::now() + Duration::from_secs(6),
        });
    }

    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // between 0 and 100
    fn percent(value: f32) -> Volume {
        Volume::new(value.round().clamp(0.0, 100.0) as u8)
    }
}
