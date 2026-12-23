//! What happens when something is pressed or reported.

use std::time::{Duration, Instant};

use iced::keyboard::{self, Key, key::Named};
use iced::widget::operation;
use iced::{Task, window};
use otonari_core::{
    Action, Answer, Event, MediaKind, MediaList, MediaUri, OutputId, PlayMode, Playback, Profile,
    ProfileId, Query, Status,
};

use super::art::{self, Key as CoverKey};
use super::shelf::Shelf;
use super::style::Look;
use super::{App, CONTENT, Message, Page, Place, Pressed, SEARCH, Seek, Turning, now_ms};
use crate::desktop::mpris::{Control, Shown};
use crate::link::Link;

const TYPING: Duration = Duration::from_millis(300);
/// How long a volume that was let go is shown while the speaker has not reported it.
const SETTLES: Duration = Duration::from_millis(1500);
/// Enough to listen to for most of a day.
const PLAYS_AT_MOST: usize = 200;
const HISTORY: usize = 50;
pub const HOME: [Shelf; 4] = [
    Shelf::Recent,
    Shelf::Playlists,
    Shelf::TopTracks,
    Shelf::TopArtists,
];

impl App {
    pub(super) fn update(&mut self, message: Message) -> Task<Message> {
        let before = (self.source(), self.playing_uri());
        // These come in quick succession, and none of them brings a new cover on the screen.
        let has_covers = !matches!(
            message,
            Message::Tick
                | Message::Cover(..)
                | Message::VolumeMoved(..)
                | Message::VolumeSent(..)
                | Message::Seeking(_)
                | Message::Released
                | Message::Resized(_)
        );
        let task = self.handle(message);
        self.follow();
        let after = (self.source(), self.playing_uri());
        let mut tasks = vec![task];
        if before.0 != after.0 {
            self.search.results = None;
            tasks.extend([self.open_shelves(), self.look_up()]);
        }
        if before != after {
            tasks.push(self.ask_heart());
        }
        if before.1 != after.1 {
            tasks.push(self.refresh_queue());
        }
        if has_covers {
            tasks.push(self.load_covers());
        }
        self.tell_desktop();
        Task::batch(tasks)
    }

    fn handle(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Told(Event::QueueChanged { .. }) => return self.refresh_queue(),
            Message::Told(event) => self.reported(event),
            Message::Go(page) => return self.go(page),
            Message::Back => return self.back(),
            Message::View(viewer) => {
                self.prefs.viewer = Some(viewer);
                self.remember();
            }
            Message::Choose(output) => {
                self.prefs.output = Some(output);
                self.remember();
                return self.refresh_queue();
            }
            Message::Loaded(profile, shelf, offset, answer) => {
                self.shelves.loaded(&profile, &shelf, offset, answer);
            }
            Message::More(shelf) => return self.load_more(shelf),
            Message::Search(text) => return self.type_search(text),
            Message::SearchNow(generation) => {
                if generation == self.search.generation {
                    return self.look_up();
                }
            }
            Message::Found(generation, answer) => self.found(generation, answer),
            Message::Play(media, mode) => return self.play(media, mode),
            Message::PlayAll(shelf) => return self.play_all(shelf),
            Message::PlayFrom(shelf, start) => {
                let tracks = self
                    .shelf(&shelf)
                    .map(|list| list.tracks.iter().skip(start));
                let tracks = tracks.into_iter().flatten();
                let media = tracks.filter_map(|item| item.uri.clone()).collect();
                return self.play(media, PlayMode::Now);
            }
            Message::Gathered(wish, place, media) => match media {
                _ if wish != self.wish => {}
                Ok(media) => return self.play_in(place, media, PlayMode::Now),
                Err(error) => self.say(error),
            },
            Message::PlayPause => return self.play_pause(),
            Message::Do(output, action) => return self.execute(output, action),
            Message::Done(command, done) => {
                self.settle(command, done.is_ok());
                match done {
                    Ok(None) => {}
                    Ok(Some(text)) | Err(text) => self.say(text),
                }
                return self.refresh_queue();
            }
            Message::VolumeMoved(output, value) => {
                if *self.dragging.get_or_insert_with(|| output.clone()) == output {
                    return self.turn(&output, value);
                }
            }
            Message::VolumeSent(output, sent) => return self.turned(&output, sent),
            Message::Seeking(position) => self.seek(position),
            Message::Released => {
                if let Some(output) = self.dragging.take() {
                    self.let_go(&output);
                }
                return self.seek_released();
            }
            Message::QueueLoaded(output, queue) => match queue {
                Err(error) if self.queue().is_some() => self.say(error),
                queue => self.queue = Some((output, queue)),
            },
            Message::Hearts(profile, uri, answer) => self.know_heart(profile, uri, answer),
            Message::Heart(uri, saved) => return self.save(uri, saved),
            Message::Hearted(done) => {
                if let Err(error) = done {
                    self.say(error);
                    return self.ask_heart();
                }
            }
            Message::Cover(key, picture) => self.covers.insert(key, picture),
            Message::Expand(room) => {
                let is_open = self.expanded.as_ref() == Some(&room);
                self.expanded = (!is_open).then_some(room);
            }
            Message::Set(setting) => return self.set(setting),
            Message::System(scheme) => {
                self.system = Some(scheme);
                self.dress();
            }
            Message::Desktop(control) => return self.desktop(control),
            Message::Key(event) => return self.key(event),
            Message::Resized(size) => {
                self.size = size;
                (self.prefs.width, self.prefs.height) = (size.width, size.height);
            }
            Message::Tick => self.tick(),
            Message::DismissToast => self.toast = None,
            Message::Close => {
                self.remember();
                return iced::exit();
            }
        }
        Task::none()
    }

    fn reported(&mut self, mut event: Event) {
        self.hold(&mut event);
        self.told(event);
    }

    /// Keeps what was pressed on the screen while rooms report what they did before.
    fn hold(&mut self, event: &mut Event) {
        let reported = match event {
            Event::PlaybackChanged { output, playback } => vec![(&*output, playback)],
            Event::OutputChanged { output } => vec![(&output.id, &mut output.playback)],
            Event::Snapshot { outputs, .. } => {
                let outputs = outputs.iter_mut();
                outputs.map(|one| (&one.id, &mut one.playback)).collect()
            }
            _ => return,
        };
        for (output, playback) in reported {
            if let Some(pressed) = self.pressed.get_mut(output) {
                pressed.reported = playback.status;
                // A list may still grow long after it has started. Before that, the old music pauses.
                let has_started = playback.status == Status::Playing;
                if pressed.shown != Status::Loading || !has_started {
                    playback.status = pressed.shown;
                }
            }
        }
    }

    /// After `command` was carried out, or failed and changed nothing.
    fn settle(&mut self, command: u64, is_done: bool) {
        let mut pressed = self.pressed.iter();
        let Some((output, _)) = pressed.find(|(_, one)| one.command == command) else {
            return;
        };
        let output = output.clone();
        if let Some(pressed) = self.pressed.remove(&output).filter(|_| !is_done)
            && let Some(room) = self.state.outputs().get(&output)
        {
            let playback = Playback {
                status: pressed.reported,
                ..room.playback.clone()
            };
            self.told(Event::PlaybackChanged { output, playback });
        }
    }

    fn told(&mut self, event: Event) {
        if let Event::VolumeChanged { output, .. } = &event {
            let is_settled = |turning: &Turning| !turning.held && !turning.busy;
            if self.turning.get(output).is_some_and(is_settled) {
                self.turning.remove(output);
            }
        }
        let before = self.state.profiles().clone();
        self.state = std::mem::take(&mut self.state).apply(event);
        for (id, old) in &before {
            let new = self.state.profiles().get(id);
            if new.is_none_or(|new| login(new) != login(old)) {
                self.shelves.forget(id);
            }
        }
        if !self.connected {
            self.connected = true;
            self.setup.open |= self.state.profiles().is_empty() && !self.prefs.welcomed;
        }
    }

    /// Whose library is shown, and from which login.
    fn source(&self) -> Option<(ProfileId, Option<u64>)> {
        let viewer = self.viewer()?;
        let profile = self.state.profiles().get(viewer)?;
        Some((viewer.clone(), login(profile)))
    }

    pub(super) fn go(&mut self, page: Page) -> Task<Message> {
        if page != self.page {
            self.history.push(std::mem::replace(&mut self.page, page));
            if self.history.len() > HISTORY {
                self.history.remove(0);
            }
        }
        self.arrive()
    }

    fn back(&mut self) -> Task<Message> {
        self.page = self.history.pop().unwrap_or(Page::Home);
        self.arrive()
    }

    fn arrive(&mut self) -> Task<Message> {
        self.setup.removing = None;
        let ready = match self.page {
            Page::Search => operation::focus(SEARCH),
            Page::Queue | Page::Playing => self.refresh_queue(),
            _ => Task::none(),
        };
        let top = operation::snap_to(CONTENT, operation::RelativeOffset::START);
        Task::batch([top, ready, self.open_shelves()])
    }

    /// The lists the current page shows.
    fn shelves_on(&self) -> Vec<Shelf> {
        match &self.page {
            Page::Home => HOME.to_vec(),
            Page::Library(shelf) => vec![shelf.clone()],
            Page::Open(entry) => vec![Shelf::of(&entry.uri)],
            _ => Vec::new(),
        }
    }

    fn open_shelves(&mut self) -> Task<Message> {
        let Some(viewer) = self.viewer().cloned() else {
            return Task::none();
        };
        let shelves = self.shelves_on().into_iter();
        let missing: Vec<_> = shelves
            .filter(|shelf| self.shelves.open(&viewer, shelf))
            .collect();
        let load = |shelf| self.load(&viewer, shelf, 0);
        Task::batch(missing.into_iter().map(load))
    }

    fn load_more(&mut self, shelf: Shelf) -> Task<Message> {
        let Some(viewer) = self.viewer().cloned() else {
            return Task::none();
        };
        match self.shelves.more(&viewer, &shelf) {
            Some(offset) => self.load(&viewer, shelf, offset),
            None => Task::none(),
        }
    }

    fn load(&self, viewer: &ProfileId, shelf: Shelf, offset: u32) -> Task<Message> {
        let viewer = viewer.clone();
        let query = shelf.query(offset);
        Task::perform(
            self.link.clone().ask(viewer.clone(), query),
            move |answer| Message::Loaded(viewer.clone(), shelf.clone(), offset, answer),
        )
    }

    fn type_search(&mut self, text: String) -> Task<Message> {
        self.search.generation += 1;
        self.search.text = text;
        self.search.error = None;
        self.search.loading = !self.search.text.trim().is_empty();
        if !self.search.loading {
            self.search.results = None;
            return Task::none();
        }
        let generation = self.search.generation;
        // Made inside the future, because a timer needs the runtime it runs in.
        let pause = async { tokio::time::sleep(TYPING).await };
        Task::perform(pause, move |()| Message::SearchNow(generation))
    }

    fn look_up(&mut self) -> Task<Message> {
        let text = self.search.text.trim().to_owned();
        let viewer = self.viewer().cloned().filter(|_| !text.is_empty());
        self.search.loading = viewer.is_some();
        let Some(viewer) = viewer else {
            return Task::none();
        };
        self.search.generation += 1;
        let generation = self.search.generation;
        let query = Query::Search { text, offset: 0 };
        Task::perform(self.link.clone().ask(viewer, query), move |answer| {
            Message::Found(generation, answer)
        })
    }

    fn found(&mut self, generation: u64, answer: Result<Answer, String>) {
        if generation != self.search.generation {
            return;
        }
        self.search.loading = false;
        match answer {
            Ok(Answer::Found(results)) => self.search.results = Some(results),
            Ok(_) => {}
            Err(error) => self.search.error = Some(error),
        }
    }

    fn play(&mut self, media: Vec<MediaUri>, mode: PlayMode) -> Task<Message> {
        match self.place() {
            Some(place) => self.play_in(place, media, mode),
            None => self.ask_for_a_room(),
        }
    }

    fn play_in(&mut self, place: Place, mut media: Vec<MediaUri>, mode: PlayMode) -> Task<Message> {
        if mode == PlayMode::Now {
            self.wish += 1;
        }
        media.truncate(PLAYS_AT_MOST);
        let Ok(media) = MediaList::try_from(media) else {
            self.say("There is nothing to play here");
            return Task::none();
        };
        let play = Action::Play {
            media,
            profile: place.profile,
            mode,
        };
        self.execute(place.output, play)
    }

    fn play_all(&mut self, shelf: Shelf) -> Task<Message> {
        if let Shelf::Tracks(whole) = shelf {
            return self.play(vec![whole], PlayMode::Now);
        }
        let Some(place) = self.place() else {
            return self.ask_for_a_room();
        };
        let Some((viewer, list)) = self.viewer().zip(self.shelf(&shelf)) else {
            return Task::none();
        };
        let known = list.tracks.iter().filter_map(|item| item.uri.clone());
        let (known, next) = (known.collect(), list.next);
        let gathered = gather(self.link.clone(), viewer.clone(), shelf, known, next);
        self.wish += 1;
        let wish = self.wish;
        Task::perform(gathered, move |media| {
            Message::Gathered(wish, place.clone(), media)
        })
    }

    fn play_pause(&mut self) -> Task<Message> {
        let Some((room, output)) = self.leader().zip(self.output()) else {
            return self.ask_for_a_room();
        };
        let action = match room.playback.status {
            Status::Playing | Status::Loading => Action::Pause,
            Status::Paused | Status::Stopped => Action::Resume,
        };
        let output = output.id.clone();
        self.execute(output, action)
    }

    fn ask_for_a_room(&mut self) -> Task<Message> {
        self.say("Choose a room first");
        if self.size.width >= otonari_design::breakpoint::DESKTOP {
            return Task::none();
        }
        self.go(Page::Rooms)
    }

    fn execute(&mut self, output: OutputId, action: Action) -> Task<Message> {
        self.followed.is_used |= self.output().is_some_and(|shown| shown.id == output);
        let room = self.state.outputs().get(&output);
        let room = room.map_or("this room", |room| room.name.as_str());
        let done = match &action {
            Action::Play { mode, .. } => match mode {
                PlayMode::Now => None,
                PlayMode::Next => Some(format!("Plays next in {room}")),
                PlayMode::Last => Some(format!("Added to the queue in {room}")),
            },
            Action::StartSleepTimer { minutes } => {
                Some(format!("{room} pauses in {minutes} minutes"))
            }
            Action::CancelSleepTimer => Some(format!("{room} keeps playing")),
            _ => None,
        };
        self.commands += 1;
        let id = self.commands;
        // Shown at once, because a speaker can take seconds to answer.
        let status = match action {
            Action::Pause => Some(Status::Paused),
            Action::Resume => Some(Status::Playing),
            Action::Play {
                mode: PlayMode::Now,
                ..
            } => Some(Status::Loading),
            _ => None,
        };
        if let Some(status) = status.filter(|_| self.link.can_change()) {
            if let Some(leader) = self.state.leader(&output) {
                let before = self.pressed.get(&leader.id);
                let reported = before.map_or(leader.playback.status, |before| before.reported);
                let pressed = Pressed {
                    command: id,
                    shown: status,
                    reported,
                };
                self.pressed.insert(leader.id.clone(), pressed);
            }
            self.expect(&output, |playback| playback.status = status);
        }
        let command = self.link.clone().execute(output, action);
        Task::perform(command, move |answer| {
            Message::Done(id, answer.map(|()| done.clone()))
        })
    }

    /// Does `action` in the room that is in the player.
    fn act(&mut self, action: Action) -> Task<Message> {
        match self.output().map(|output| output.id.clone()) {
            Some(output) => self.execute(output, action),
            None => Task::none(),
        }
    }

    fn turn(&mut self, output: &OutputId, value: f32) -> Task<Message> {
        let before = self.turning.get(output);
        let turning = Turning {
            value,
            sent: before.and_then(|turning| turning.sent),
            busy: before.is_some_and(|turning| turning.busy),
            held: true,
            since: Instant::now(),
        };
        self.turning.insert(output.clone(), turning);
        self.send_volume(output)
    }

    fn let_go(&mut self, output: &OutputId) {
        if let Some(turning) = self.turning.get_mut(output) {
            turning.held = false;
            turning.since = Instant::now();
        }
    }

    fn send_volume(&mut self, output: &OutputId) -> Task<Message> {
        let Some(turning) = self.turning.get_mut(output) else {
            return Task::none();
        };
        let volume = Self::percent(turning.value);
        if turning.busy || turning.sent == Some(volume) {
            return Task::none();
        }
        turning.busy = true;
        turning.sent = Some(volume);
        let output = output.clone();
        let action = Action::SetVolume { volume };
        let command = self.link.clone().execute(output.clone(), action);
        Task::perform(command, move |sent| {
            Message::VolumeSent(output.clone(), sent)
        })
    }

    fn turned(&mut self, output: &OutputId, sent: Result<(), String>) -> Task<Message> {
        if let Err(error) = sent {
            self.turning.remove(output);
            self.say(error);
            return Task::none();
        }
        if let Some(turning) = self.turning.get_mut(output) {
            turning.busy = false;
        }
        self.send_volume(output)
    }

    fn seek(&mut self, position: f32) {
        if let Some(seek) = &mut self.seeking {
            seek.position = position;
        } else if let Some(room) = self.leader().map(|leader| leader.id.clone()) {
            let track = self.playing_uri();
            self.seeking = Some(Seek {
                room,
                track,
                position,
            });
        }
    }

    fn seek_released(&mut self) -> Task<Message> {
        // Nothing when another track has started meanwhile.
        let position = self.sought();
        let Some((position, seek)) = position.zip(self.seeking.take()) else {
            return Task::none();
        };
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // not negative
        self.seek_to(seek.room, position.max(0.0) as u64)
    }

    /// Shows what a command will change in the room that leads `output`, until the speaker tells.
    fn expect(&mut self, output: &OutputId, change: impl FnOnce(&mut Playback)) {
        let Some(leader) = self.state.leader(output) else {
            return;
        };
        let now = now_ms();
        let mut playback = Playback {
            position_ms: leader.playback.position_at(now),
            measured_at_ms: now,
            ..leader.playback.clone()
        };
        change(&mut playback);
        let output = leader.id.clone();
        self.told(Event::PlaybackChanged { output, playback });
    }

    /// Shows the new position at once: a jump back to the old one looks broken.
    fn seek_to(&mut self, leader: OutputId, position_ms: u64) -> Task<Message> {
        self.expect(&leader, |playback| playback.position_ms = position_ms);
        self.execute(leader, Action::Seek { position_ms })
    }

    fn playing_uri(&self) -> Option<MediaUri> {
        self.item()?.uri.clone()
    }

    fn refresh_queue(&self) -> Task<Message> {
        if !matches!(self.page, Page::Queue | Page::Playing) {
            return Task::none();
        }
        match self.leader().map(|leader| leader.id.clone()) {
            Some(output @ (OutputId::Sonos(_) | OutputId::Local)) => {
                Task::perform(self.link.clone().queue(output.clone()), move |queue| {
                    Message::QueueLoaded(output.clone(), queue)
                })
            }
            _ => Task::none(),
        }
    }

    fn ask_heart(&mut self) -> Task<Message> {
        self.heart = None;
        let uri = self.playing_uri();
        let track = uri.filter(|uri| uri.kind() == MediaKind::Track);
        let Some((viewer, uri)) = self.viewer().cloned().zip(track) else {
            return Task::none();
        };
        let media = vec![uri.clone()];
        let answer = self
            .link
            .clone()
            .ask(viewer.clone(), Query::AreSaved { media });
        Task::perform(answer, move |answer| {
            Message::Hearts(viewer.clone(), uri.clone(), answer)
        })
    }

    fn know_heart(&mut self, profile: ProfileId, uri: MediaUri, answer: Result<Answer, String>) {
        let is_current =
            self.viewer() == Some(&profile) && self.playing_uri().as_ref() == Some(&uri);
        if let (Ok(Answer::Saved(saved)), true) = (answer, is_current) {
            self.heart = saved.first().map(|saved| (profile, uri, *saved));
        }
    }

    fn save(&mut self, uri: MediaUri, saved: bool) -> Task<Message> {
        let Some(viewer) = self.viewer().cloned() else {
            return Task::none();
        };
        self.heart = Some((viewer.clone(), uri.clone(), saved));
        self.shelves.outdated(&viewer, &Shelf::Liked);
        Task::perform(self.link.clone().save(viewer, uri, saved), Message::Hearted)
    }

    fn load_covers(&mut self) -> Task<Message> {
        let missing = self.covers.missing(self.pictures());
        let load = |key: CoverKey| {
            Task::perform(art::load(self.link.clone(), key), |(key, picture)| {
                Message::Cover(key, picture)
            })
        };
        Task::batch(missing.into_iter().map(load))
    }

    /// The covers on the current page and in the rooms.
    pub(super) fn pictures(&self) -> Vec<CoverKey> {
        use art::Size::{Card, Full, Row};
        let rooms = self.state.outputs().values();
        let items = rooms.filter_map(|room| room.playback.item.as_ref());
        let mut urls: Vec<_> = items.map(|item| (item.art_url.as_ref(), Row)).collect();
        for shelf in self.shelves_on() {
            if let Some(list) = self.shelf(&shelf) {
                urls.extend(list.tracks.iter().map(|item| (item.art_url.as_ref(), Row)));
                let entries = list.entries.iter();
                urls.extend(entries.map(|entry| (entry.art_url.as_ref(), Card)));
            }
        }
        match (&self.page, &self.search.results) {
            (Page::Playing, _) => {
                urls.push((self.item().and_then(|item| item.art_url.as_ref()), Full));
            }
            (Page::Open(entry), _) => urls.push((entry.art_url.as_ref(), Card)),
            (Page::Search, Some(found)) => {
                urls.extend(found.tracks.iter().map(|item| (item.art_url.as_ref(), Row)));
                let entries = [&found.albums, &found.artists, &found.playlists];
                let entries = entries.into_iter().flatten();
                urls.extend(entries.map(|entry| (entry.art_url.as_ref(), Card)));
            }
            _ => {}
        }
        if let (Page::Queue | Page::Playing, Some((_, Ok(queue)))) = (&self.page, &self.queue) {
            urls.extend(queue.items.iter().map(|item| (item.art_url.as_ref(), Row)));
        }
        let urls = urls.into_iter();
        urls.filter_map(|(url, size)| Some((url?.clone(), size)))
            .collect()
    }

    fn tell_desktop(&self) {
        let playback = self.leader().map(|leader| leader.playback.clone());
        let volume = self.output().map_or(0, |output| output.volume.percent());
        let now = Shown {
            playback: playback.unwrap_or_default(),
            volume: f64::from(volume) / 100.0,
        };
        self.shown.send_if_modified(|shown| {
            let changed = *shown != now;
            *shown = now;
            changed
        });
    }

    fn desktop(&mut self, control: Control) -> Task<Message> {
        let (output, leader) = (self.output().cloned(), self.leader().cloned());
        match control {
            Control::Raise => window::latest()
                .and_then(|id| Task::batch([window::minimize(id, false), window::gain_focus(id)])),
            Control::Quit => Task::done(Message::Close),
            Control::PlayPause => self.play_pause(),
            Control::Play => self.act(Action::Resume),
            Control::Pause => self.act(Action::Pause),
            Control::Next => self.act(Action::Next),
            Control::Previous => self.act(Action::Previous),
            Control::Shuffle(shuffle) => self.act(Action::SetShuffle { shuffle }),
            Control::Repeat(repeat) => self.act(Action::SetRepeat { repeat }),
            Control::SeekTo(position) => match leader {
                Some(leader) => self.seek_to(leader.id, position),
                None => Task::none(),
            },
            Control::SeekBy(by) => match leader {
                Some(leader) => {
                    let position = leader.playback.position_at(now_ms());
                    self.seek_to(leader.id, position.saturating_add_signed(by))
                }
                None => Task::none(),
            },
            Control::Volume(volume) => match output {
                Some(output) => {
                    #[allow(clippy::cast_possible_truncation)] // between 0 and 1
                    let task = self.turn(&output.id, (volume * 100.0) as f32);
                    self.let_go(&output.id);
                    task
                }
                None => Task::none(),
            },
        }
    }

    /// Only keys that no text field took.
    fn key(&mut self, event: keyboard::Event) -> Task<Message> {
        let keyboard::Event::KeyPressed { key, modifiers, .. } = event else {
            return Task::none();
        };
        match (key.as_ref(), modifiers.command()) {
            (Key::Character("q"), true) => Task::done(Message::Close),
            _ if self.setup.open => Task::none(),
            (Key::Named(Named::Space), false) => self.play_pause(),
            (Key::Named(Named::Escape), _) if !self.history.is_empty() => self.back(),
            (Key::Character("k" | "f"), true) | (Key::Character("/"), false) => {
                self.go(Page::Search)
            }
            (Key::Named(Named::ArrowRight), true) => self.act(Action::Next),
            (Key::Named(Named::ArrowLeft), true) => self.act(Action::Previous),
            _ => Task::none(),
        }
    }

    fn tick(&mut self) {
        let now = Instant::now();
        self.turning.retain(|_, turning| {
            turning.held || turning.busy || now.duration_since(turning.since) < SETTLES
        });
        self.toast = self.toast.take().filter(|toast| toast.until > now);
    }

    pub(super) fn dress(&mut self) {
        self.look = Look::of(self.prefs.appearance.scheme(self.system));
        self.theme = self.look.theme();
    }

    pub(super) fn remember(&self) {
        let path = self.path.as_ref().filter(|_| self.link.can_change());
        if let Some(path) = path {
            self.prefs.save(path);
        }
    }
}

/// Changes when somebody logs in or out, maybe to another account.
fn login(profile: &Profile) -> Option<u64> {
    let since = profile.login_until.unwrap_or_default();
    profile.has_spotify.then_some(since)
}

/// `known` and what follows it, until there is enough to play.
async fn gather(
    link: Link,
    viewer: ProfileId,
    shelf: Shelf,
    known: Vec<MediaUri>,
    next: Option<u32>,
) -> Result<Vec<MediaUri>, String> {
    let (mut media, mut next) = (known, next);
    while let Some(offset) = next.filter(|_| media.len() < PLAYS_AT_MOST) {
        let answer = link.clone().ask(viewer.clone(), shelf.query(offset)).await;
        match answer {
            Ok(Answer::Tracks(page)) => {
                media.extend(page.items.into_iter().filter_map(|item| item.uri));
                next = page.next;
            }
            // What is known already is better than silence.
            Err(_) if !media.is_empty() => break,
            Err(error) => return Err(error),
            Ok(_) => break,
        }
    }
    Ok(media)
}

#[cfg(test)]
mod tests;
