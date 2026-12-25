//! What is on the screen, and what happens when something is pressed or reported.

mod library;
mod menu;
mod play;

use std::sync::Arc;

use leptos::prelude::*;
use leptos::task::spawn_local;
use otonari_core::api::Setup;
use otonari_core::client::{Dials, Followed, Menu, Presses, Searches, Shelves};
use otonari_core::{
    Action, Edit, Event, Item, MediaUri, Output, OutputId, Profile, ProfileId, Queue,
    SearchResults, State,
};
use wasm_bindgen::JsCast as _;

pub use self::play::{is_on, press};
use crate::api::{self, Failure};
use crate::prefs::{self, Prefs};

const TICK: std::time::Duration = std::time::Duration::from_millis(500);
const TOAST: std::time::Duration = std::time::Duration::from_secs(6);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Session {
    /// Not known yet.
    Unknown,
    Unreachable,
    LoggedOut,
    Open,
}

#[derive(Debug, Clone, Default)]
pub struct Search {
    pub text: String,
    /// Counts changes, so that late answers are told apart.
    generation: u64,
    pub results: Option<SearchResults>,
    pub loading: bool,
    pub error: Option<String>,
}

/// A jump within a track that is being chosen.
#[derive(Debug, Clone, PartialEq)]
struct Seek {
    room: OutputId,
    track: Option<MediaUri>,
    position: f64,
}

type Shown = Option<(OutputId, Result<Queue, String>)>;
type Navigate = Arc<dyn Fn(&str) + Send + Sync>;

/// Everything the views share. Copies are the same app.
#[derive(Clone, Copy)]
pub struct App {
    pub session: RwSignal<Session>,
    pub state: RwSignal<State>,
    /// Before the first answer nothing is known, and nothing is missing either.
    pub connected: RwSignal<bool>,
    pub online: RwSignal<bool>,
    pub prefs: RwSignal<Prefs>,
    /// Whether the first-start screen is shown.
    pub welcome: RwSignal<bool>,
    pub shelves: RwSignal<Shelves>,
    pub search: RwSignal<Search>,
    pub queue: RwSignal<Shown>,
    pub setup: RwSignal<Option<Setup>>,
    pub menu: RwSignal<Option<Menu>>,
    /// Where the menu was asked for.
    pub menu_at: RwSignal<(i32, i32)>,
    /// Makes a mix into a playlist, until that is done.
    pub keeping: RwSignal<Option<Edit>>,
    pub toast: RwSignal<Option<String>>,
    /// The engine's time, for progress bars.
    pub now: RwSignal<u64>,
    dials: RwSignal<Dials>,
    seeking: RwSignal<Option<Seek>>,
    followed: RwSignal<Followed>,
    heart: RwSignal<Option<(ProfileId, MediaUri, bool)>>,
    queue_changes: RwSignal<u32>,
    /// Counts changes of libraries, so that the lists on the screen are opened again.
    pub library_changes: RwSignal<u32>,
    /// Counts what was looked up after following a link from elsewhere.
    pub names_found: RwSignal<u32>,
    /// Counts questions, so that a late answer does not replace a newer one.
    queue_asked: StoredValue<u32>,
    toasts: StoredValue<u32>,
    pub listening: StoredValue<u32>,
    presses: StoredValue<Presses>,
    /// How far the engine's clock is ahead of this one.
    ahead_ms: StoredValue<f64>,
    /// Counts what was asked to play, so that a list that took long does not replace later music.
    wish: StoredValue<u64>,
    navigate: StoredValue<Option<Navigate>>,
    pub viewer: Memo<Option<ProfileId>>,
    /// Whose library is shown, and from which login.
    source: Memo<Option<(ProfileId, u64)>>,
    /// What the player shows: the chosen room, or while there is none, one where something plays.
    pub output: Memo<Option<Output>>,
    /// The room that decides what is heard at `output`.
    pub leader: Memo<Option<Output>>,
    pub item: Memo<Option<Item>>,
}

pub fn use_app() -> App {
    expect_context()
}

impl App {
    pub fn new() -> Self {
        let state = RwSignal::new(State::default());
        let prefs = RwSignal::new(Prefs::load());
        let followed = RwSignal::new(Followed::default());
        let viewer = Memo::new(move |_| {
            let chosen = prefs.with(|prefs| prefs.viewer.clone());
            state.with(|state| state.viewer(chosen.as_ref()).cloned())
        });
        let source = Memo::new(move |_| {
            let viewer = viewer.get()?;
            let since = state.with(|state| login(state.profiles().get(&viewer)?))?;
            Some((viewer, since))
        });
        let output = Memo::new(move |_| {
            let chosen = prefs.with(|prefs| prefs.output.clone());
            let followed = followed.with(|followed| followed.room.clone());
            state.with(|state| {
                let known = |id: Option<OutputId>| state.outputs().get(&id?).cloned();
                known(chosen).or_else(|| known(followed))
            })
        });
        let leader = Memo::new(move |_| {
            let id = output.with(|output| output.as_ref().map(|output| output.id.clone()))?;
            state.with(|state| state.leader(&id).cloned())
        });
        let item = Memo::new(move |_| {
            leader.with(|leader| leader.as_ref().and_then(|room| room.playback.item.clone()))
        });
        let app = Self {
            session: RwSignal::new(Session::Unknown),
            state,
            connected: RwSignal::new(false),
            online: RwSignal::new(false),
            prefs,
            welcome: RwSignal::new(false),
            shelves: RwSignal::default(),
            search: RwSignal::default(),
            queue: RwSignal::new(None),
            setup: RwSignal::new(None),
            menu: RwSignal::new(None),
            menu_at: RwSignal::new((0, 0)),
            keeping: RwSignal::new(None),
            toast: RwSignal::new(None),
            now: RwSignal::new(0),
            dials: RwSignal::default(),
            seeking: RwSignal::new(None),
            followed,
            heart: RwSignal::new(None),
            queue_changes: RwSignal::new(0),
            library_changes: RwSignal::new(0),
            names_found: RwSignal::new(0),
            queue_asked: StoredValue::new(0),
            toasts: StoredValue::new(0),
            listening: StoredValue::new(0),
            presses: StoredValue::default(),
            ahead_ms: StoredValue::new(0.0),
            wish: StoredValue::new(0),
            navigate: StoredValue::new(None),
            viewer,
            source,
            output,
            leader,
            item,
        };
        app.watch();
        app
    }

    fn watch(self) {
        spawn_local(self.look_at_session());
        Effect::new(move |_| {
            if self.session.get() == Session::Open {
                self.listening.update_value(|turn| *turn += 1);
                let turn = self.listening.get_value();
                spawn_local(crate::events::listen(self, turn));
            } else {
                self.connected.set(false);
            }
        });
        Effect::new(move |_| self.prefs.with(Prefs::save));
        set_interval(move || self.tick(), TICK);
        Effect::new(move |before: Option<()>| {
            self.source.track();
            if before.is_some() {
                self.search.update(|search| search.results = None);
                self.menu.set(None);
                self.look_up();
            }
        });
        Effect::new(move |_| self.ask_heart(self.source.get(), self.playing()));
    }

    pub async fn look_at_session(self) {
        let session = api::get::<otonari_core::api::Session>("/api/session").await;
        let session = match session {
            Ok(session) => {
                if session.version != env!("CARGO_PKG_VERSION") {
                    load_again(&session.version);
                }
                Session::Open
            }
            Err(Failure::LoggedOut) => Session::LoggedOut,
            // An open page keeps what it shows and tries again.
            Err(_) if self.session.get_untracked() == Session::Open => Session::Open,
            Err(_) => Session::Unreachable,
        };
        if self.session.get_untracked() != session {
            self.session.set(session);
        }
    }

    pub fn log_out(self) {
        spawn_local(async move {
            let done = api::tell("/api/logout", &()).await;
            if self.noted(done).is_ok() {
                // Leaves nothing of the household behind.
                self.prefs
                    .update_untracked(|prefs| prefs.searches = Searches::default());
                self.prefs.with_untracked(Prefs::save);
                let _ = window().location().replace("/");
            }
        });
    }

    /// Shows the login when it is needed, and leaves the reason for everything else.
    pub fn noted<T>(self, answer: Result<T, Failure>) -> Result<T, String> {
        answer.map_err(|failure| {
            if failure == Failure::LoggedOut {
                self.session.set(Session::LoggedOut);
            }
            failure.to_string()
        })
    }

    pub fn say(self, text: impl Into<String>) {
        self.toast.set(Some(text.into()));
        self.toasts.update_value(|count| *count += 1);
        let this = self.toasts.get_value();
        let hide = move || {
            if self.toasts.get_value() == this {
                self.toast.set(None);
            }
        };
        set_timeout(hide, TOAST);
    }

    pub fn set_navigate(self, navigate: impl Fn(&str) + Send + Sync + 'static) {
        self.navigate.set_value(Some(Arc::new(navigate)));
    }

    pub fn go(self, path: &str) {
        if let Some(navigate) = self.navigate.get_value() {
            navigate(path);
        }
    }

    /// The engine's time.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // long after 1970
    pub fn now_ms(self) -> u64 {
        (js_sys::Date::now() + self.ahead_ms.get_value()) as u64
    }

    fn tick(self) {
        if document().hidden() {
            return;
        }
        let now = self.now_ms();
        if self.state.with_untracked(State::is_playing) {
            self.now.set(now);
        }
        if !self.dials.with_untracked(Dials::is_empty) {
            self.dials.update(|dials| dials.tick(now));
        }
    }

    pub fn reported(self, mut event: Event) {
        match &event {
            #[allow(clippy::cast_precision_loss)] // exact for a few thousand years
            Event::Snapshot { now_ms, .. } => {
                self.ahead_ms
                    .set_value(*now_ms as f64 - js_sys::Date::now());
                self.queue_changes.update(|count| *count += 1);
            }
            Event::QueueChanged { .. } => self.queue_changes.update(|count| *count += 1),
            _ => {}
        }
        self.presses
            .update_value(|presses| presses.hold(&mut event));
        self.told(event);
        if !self.connected.get_untracked() {
            let is_empty = self
                .state
                .with_untracked(|state| state.profiles().is_empty());
            let is_new = is_empty && !self.prefs.with_untracked(|prefs| prefs.welcomed);
            self.welcome.set(is_new);
            self.connected.set(true);
        }
    }

    fn told(self, event: Event) {
        if let Event::VolumeChanged { output, .. } = &event {
            self.dials.update(|dials| dials.reported(output));
        }
        let before = self.state.with_untracked(|state| state.profiles().clone());
        self.state
            .update(|state| *state = std::mem::take(state).apply(event));
        self.now.set(self.now_ms());
        for (id, old) in &before {
            let new = self
                .state
                .with_untracked(|state| state.profiles().get(id).map(login));
            if new != Some(login(old)) {
                self.shelves.update(|shelves| shelves.forget(id));
                prefs::forget(id);
            }
            if new.is_none() {
                self.prefs.update(|prefs| prefs.searches.forget(id));
            }
        }
        self.follow();
    }

    /// Moves the player to where something plays, if it has nothing to show. Not while somebody
    /// holds one of its controls.
    fn follow(self) {
        if self.dials.with_untracked(Dials::is_held) || self.seeking.with_untracked(Option::is_some)
        {
            return;
        }
        let before = self.followed.get_untracked();
        let after = self
            .state
            .with_untracked(|state| before.clone().follow(state));
        if after != before {
            self.followed.set(after);
        }
    }

    pub fn choose(self, output: OutputId) {
        self.prefs.update(|prefs| prefs.output = Some(output));
    }

    pub fn name(self, id: &ProfileId) -> String {
        self.state.with(|state| {
            let profile = state.profiles().get(id);
            profile.map_or_else(|| id.to_string(), |profile| profile.name.clone())
        })
    }

    /// Only keys that nothing else on the page wants.
    pub fn key(self, event: &web_sys::KeyboardEvent) {
        if self.menu.with_untracked(Option::is_some) {
            return;
        }
        let target = event.target().and_then(|target| target.dyn_into().ok());
        let target = target.map(|target: web_sys::HtmlElement| target.tag_name());
        let is_typing = target.as_deref() == Some("INPUT");
        let is_control = is_typing || matches!(target.as_deref(), Some("BUTTON" | "A"));
        let with_control = event.ctrl_key() || event.meta_key();
        match (event.key().as_str(), with_control) {
            (" ", false) if !is_control => self.play_pause(),
            ("/", false) if !is_typing => self.go("/search"),
            ("k", true) => self.go("/search"),
            ("ArrowRight", true) if !is_typing && !event.meta_key() => self.act(Action::Next),
            ("ArrowLeft", true) if !is_typing && !event.meta_key() => self.act(Action::Previous),
            _ => return,
        }
        event.prevent_default();
    }
}

/// Changes when somebody logs in or out, maybe to another account.
fn login(profile: &Profile) -> Option<u64> {
    let since = profile.login_until.unwrap_or_default();
    profile.has_spotify.then_some(since)
}

/// Fetches the web app that belongs to the server's `version`. Once, in case something on the way
/// keeps handing out the old one.
fn load_again(version: &str) {
    const KEY: &str = "loaded-for";
    let Some(storage) = window().session_storage().ok().flatten() else {
        return;
    };
    if storage.get_item(KEY).ok().flatten().as_deref() != Some(version) {
        let _ = storage.set_item(KEY, version);
        let _ = window().location().reload();
    }
}
