//! Otonari's window.

mod art;
mod icon;
mod menu;
mod playing;
mod pointed;
mod prefs;
mod release;
mod settings;
mod sortable;
mod style;
mod update;
mod view;
mod widget;

#[cfg(test)]
mod preview;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use iced::keyboard;
use iced::{Point, Size, Subscription, Task, Theme, window};
use otonari_core::client::{
    Dials, Followed, List, Made, Menu, Place, Presses, Shelf, Shelves, Subject,
};
use otonari_core::{
    Action, Answer, Edit, Entry, Event, Item, MediaUri, Output, OutputId, PlayMode, ProfileId,
    Queue, SearchResults, State, Status, Volume,
};
use otonari_design::Scheme;
use tokio::sync::watch;

use crate::desktop::agent::{self, Door};
use crate::desktop::mpris::{Control, Shown};
use crate::desktop::{appearance, mpris};
use crate::link::Link;
use art::Covers;
use menu::Pick;
use prefs::Prefs;
use release::{Renewal, Step};
use settings::{Setting, Setup};
use style::Look;

const PREFS: &str = "window.json";
const SEARCH: &str = "search";
const CONTENT: &str = "content";
/// The queue next to what plays.
const BESIDE: &str = "beside";
/// How many of the songs played the most are on the first page.
const MOST_PLAYED: usize = 5;
/// Earlier searches to offer while somebody types.
const OFFERED: usize = 5;
const MIN_SIZE: Size = Size::new(360.0, 560.0);

/// What to do once the window is closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    Quit,
    /// An update is in place.
    StartAgain,
}

/// `folder` has the settings, and what the window remembers.
pub fn run(link: Link, folder: &Path) -> Result<Next, iced::Error> {
    let folder = folder.to_owned();
    let loaded = Prefs::load(&folder.join(PREFS));
    let size = Size::new(loaded.width, loaded.height).max(MIN_SIZE);
    let restart = Arc::new(AtomicBool::new(false));
    let asked = Arc::clone(&restart);
    let boot = move || {
        let mut app = App::new(
            link.clone(),
            Prefs::load(&folder.join(PREFS)),
            Some(folder.clone()),
        );
        app.renewal = Renewal::new(link.can_change(), Arc::clone(&asked));
        let start = app.start();
        (app, start)
    };
    iced::application(boot, App::update, App::view)
        .title(App::title)
        .theme(App::theme)
        .subscription(App::subscription)
        .settings(widget::settings())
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
        .run()?;
    Ok(if restart.load(Ordering::Relaxed) {
        Next::StartAgain
    } else {
        Next::Quit
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Page {
    Home,
    Search,
    Library(Shelf),
    /// An album, a playlist or an artist.
    Open(Entry),
    /// A mix, a mood or a station.
    Made(Made),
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
    /// The text is complete: somebody pressed enter, or left the field.
    Searched,
    /// Searches for something from before.
    SearchAgain(String),
    ForgetSearch(String),
    Found(u64, Result<Answer, String>),
    Play(Vec<MediaUri>, PlayMode),
    PlayAll(Shelf),
    /// Makes a playlist with the same songs.
    Keep(Made),
    /// Plays the tracks of a list from this one on.
    PlayFrom(Shelf, usize),
    Do(OutputId, Action),
    /// Puts a row of the queue in front of another one.
    MoveInQueue(usize, usize),
    /// The same in a playlist.
    Rearrange(Shelf, usize, usize),
    /// With the new version of the playlist.
    PlaylistChanged(ProfileId, Shelf, Result<String, String>),
    /// Moves a list on while something is dragged at its edge.
    Scroll(&'static str, f32),
    /// The text says what happened when it is not obvious.
    Done(u64, Result<Option<String>, String>),
    VolumeMoved(OutputId, f32),
    VolumeSent(OutputId, Result<(), String>),
    Seeking(f32),
    /// The pointer let go, wherever it is.
    Released,
    /// With how many moves had been shown when it was asked for.
    QueueLoaded(u32, OutputId, Result<Queue, String>),
    Hearts(ProfileId, MediaUri, Result<Answer, String>),
    Heart(MediaUri, bool),
    /// Whether that changed the library.
    Hearted(ProfileId, MediaUri, Result<(), String>),
    /// Opens a menu there.
    Offer(Box<Subject>, Point),
    Menu(Pick),
    /// Gathered from a list that is longer than what is shown, for the wish with this number.
    Gathered(u64, Place, Result<Vec<MediaUri>, String>),
    PlayPause,
    Cover(art::Key, Option<art::Picture>),
    /// Shows or hides what else a room can do.
    Expand(OutputId),
    Set(Setting),
    Renew(Step),
    System(Scheme),
    Desktop(Control),
    Key(keyboard::Event),
    Resized(Size),
    Tick,
    DismissToast,
    Close,
}

/// A jump within a track that is being chosen.
#[derive(Debug, Clone)]
struct Seek {
    room: OutputId,
    track: Option<MediaUri>,
    position: f32,
}

#[derive(Debug, Default)]
struct Search {
    text: String,
    /// Whether somebody still types, and earlier searches may cover the results.
    is_typed: bool,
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

pub struct App {
    link: Link,
    prefs: Prefs,
    /// Previews have none.
    folder: Option<PathBuf>,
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
    dials: Dials,
    /// The room whose volume is under the pointer. Another one may take its place on the screen.
    dragging: Option<OutputId>,
    seeking: Option<Seek>,
    followed: Followed,
    presses: Presses,
    /// Counts what was asked to play, so that a list that took long does not replace later music.
    wish: u64,
    queue: Option<(OutputId, Result<Queue, String>)>,
    queue_moves: u32,
    /// Whether the viewer has saved a track.
    heart: Option<(ProfileId, MediaUri, bool)>,
    expanded: Option<OutputId>,
    menu: Option<(Menu, Point)>,
    /// Makes a mix into a playlist, until that is done.
    keeping: Option<Edit>,
    setup: Setup,
    renewal: Renewal,
    /// Open while AI agents get in.
    door: Option<Door>,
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
    fn new(link: Link, prefs: Prefs, folder: Option<PathBuf>) -> Self {
        let look = Look::of(prefs.appearance.scheme(None));
        let mut setup = Setup::new(&link.settings());
        setup.open &= !prefs.welcomed;
        if let Some(folder) = &folder {
            setup.agent_command = agent::command(folder);
        }
        let lets_agents_in = prefs.agent && link.can_change();
        let mut app = Self {
            size: Size::new(prefs.width, prefs.height),
            link,
            prefs,
            folder,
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
            dials: Dials::default(),
            dragging: None,
            seeking: None,
            followed: Followed::default(),
            presses: Presses::default(),
            wish: 0,
            queue: None,
            queue_moves: 0,
            heart: None,
            expanded: None,
            menu: None,
            keeping: None,
            setup,
            renewal: Renewal::default(),
            door: None,
            toast: None,
            shown: watch::Sender::new(Shown::default()),
        };
        if let Err(error) = app.let_agents_in(lets_agents_in) {
            app.say(error);
        }
        app
    }

    fn start(&self) -> Task<Message> {
        Task::batch([
            Task::run(self.link.clone().events(), Message::Told),
            Task::run(mpris::serve(self.shown.subscribe()), Message::Desktop),
            Task::perform(asked_to_stop(), |()| Message::Close),
            Task::done(Message::Renew(Step::Due)),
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
        let moving = self.toast.is_some() || !self.dials.is_empty() || self.state.is_playing();
        Subscription::batch([
            Subscription::run(appearance::changes).map(Message::System),
            keyboard::listen().map(Message::Key),
            window::resize_events().map(|(_, size)| Message::Resized(size)),
            window::close_requests().map(|_| Message::Close),
            iced::event::listen_with(released),
            iced::time::every(release::HOUR).map(|_| Message::Renew(Step::Due)),
            if moving {
                iced::time::every(Duration::from_millis(500)).map(|_| Message::Tick)
            } else {
                Subscription::none()
            },
        ])
    }

    fn viewer(&self) -> Option<&ProfileId> {
        self.state.viewer(self.prefs.viewer.as_ref())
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
        self.followed = std::mem::take(&mut self.followed).follow(&self.state);
    }

    fn place(&self) -> Option<Place> {
        self.state.place(&self.target()?.id, self.viewer())
    }

    /// Where the pointer wants to go in the current track.
    fn sought(&self) -> Option<f32> {
        let seek = self.seeking.as_ref()?;
        let leader = self.leader()?;
        let track = leader.playback.item.as_ref();
        let track = track.and_then(|item| item.uri.as_ref());
        (seek.room == leader.id && seek.track.as_ref() == track).then_some(seek.position)
    }

    /// How much of the track in `room` is over, or would be where the pointer wants to go.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // positions in a track
    fn share(&self, room: &Output) -> Option<f32> {
        let is_shown = self.leader().is_some_and(|leader| leader.id == room.id);
        let sought = self.sought().filter(|_| is_shown);
        let position = sought.map(|position| position.max(0.0) as u64);
        let position = position.unwrap_or_else(|| room.playback.position_at(now_ms()));
        room.playback.share_of(position).map(|share| share as f32)
    }

    /// The room that decides what is heard at [`output`](Self::output).
    fn leader(&self) -> Option<&Output> {
        self.state.leader(&self.output()?.id)
    }

    fn item(&self) -> Option<&Item> {
        self.leader()?.playback.item.as_ref()
    }

    fn volume(&self, output: &Output) -> f32 {
        let turned = self.dials.value(&output.id);
        turned.unwrap_or_else(|| f32::from(output.volume.percent()))
    }

    /// Earlier searches to show below the field.
    fn offered(&self) -> Vec<&str> {
        let most = match (self.search.text.trim(), self.search.is_typed) {
            ("", _) => usize::MAX,
            (_, true) => OFFERED,
            (_, false) => 0,
        };
        let Some(viewer) = self.viewer() else {
            return Vec::new();
        };
        let mut offered = self.prefs.searches.matching(viewer, &self.search.text);
        offered.truncate(most);
        offered
    }

    fn shelf(&self, shelf: &Shelf) -> Option<&List> {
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
