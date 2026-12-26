//! What happens when something is pressed or reported.

use std::num::NonZeroU32;
use std::time::{Duration, Instant};

use iced::keyboard::{self, Key, key::Named};
use iced::widget::operation;
use iced::{Task, window};
use otonari_core::client::{HOME, PERIODS, Shelf, foresee, outcome};
use otonari_core::{
    Action, Answer, Event, MediaKind, MediaUri, OutputId, PlayMode, Playback, PlaylistChange,
    Profile, ProfileId, Query, Queue, Status, Volume,
};

use super::art::{self, Key as CoverKey};
use super::style::Look;
use super::{App, CONTENT, MOST_PLAYED, Message, PREFS, Page, SEARCH, Seek, now_ms};
use crate::desktop::mpris::{Control, Shown};

const TYPING: Duration = Duration::from_millis(300);
const HISTORY: usize = 50;

mod play;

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
                | Message::Scroll(..)
                | Message::Released
                | Message::Resized(_)
        );
        let task = self.handle(message);
        self.follow();
        let after = (self.source(), self.playing_uri());
        let mut tasks = vec![task];
        if before.0 != after.0 {
            self.search.results = None;
            self.menu = None;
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
                self.leave_search();
                self.prefs.viewer = Some(viewer);
                self.remember();
            }
            Message::Choose(output) => {
                self.prefs.output = Some(output);
                self.remember();
                return self.refresh_queue();
            }
            Message::Loaded(profile, shelf, offset, answer) => {
                return self.loaded(&profile, &shelf, offset, answer);
            }
            Message::More(shelf) => return self.load_more(shelf),
            Message::Search(text) => return self.type_search(text),
            Message::SearchNow(generation) => {
                if generation == self.search.generation {
                    return self.look_up();
                }
            }
            Message::Searched => self.keep_search(),
            Message::SearchAgain(text) => return self.search_again(text),
            Message::ForgetSearch(text) => return self.forget_search(&text),
            Message::Found(generation, answer) => self.found(generation, answer),
            Message::Play(media, mode) => return self.play(media, mode),
            Message::PlayAll(shelf) => return self.play_all(shelf),
            Message::Keep(made) => return self.keep(&made),
            Message::PlayFrom(shelf, start) => return self.play_from(&shelf, start),
            Message::Gathered(wish, place, media) => match media {
                _ if wish != self.wish => {}
                Ok(media) => return self.play_in(place, media, None, PlayMode::Now),
                Err(error) => self.say(error),
            },
            Message::PlayPause => return self.play_pause(),
            Message::Do(output, action) => return self.execute(output, action),
            Message::MoveInQueue(from, before) => return self.move_in_queue(from, before),
            Message::Rearrange(shelf, from, before) => return self.rearrange(&shelf, from, before),
            Message::PlaylistChanged(who, list, done) => {
                return self.playlist_changed(&who, &list, done);
            }
            Message::Scroll(list, y) => return scroll(list, y),
            Message::Done(command, done) => {
                let settled = self.presses.settle(&self.state, command, done.is_ok());
                if let Some(event) = settled {
                    self.told(event);
                }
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
            Message::Released => return self.released(),
            Message::QueueLoaded(moves, output, queue) => self.know_queue(moves, output, queue),
            Message::Hearts(profile, uri, answer) => self.know_heart(profile, uri, answer),
            Message::Heart(uri, saved) => return self.save(uri, saved),
            Message::Hearted(who, uri, done) => return self.hearted(&who, &uri, done),
            Message::Offer(subject, at) => return self.offer(*subject, at),
            Message::Menu(pick) => return self.pick(pick),
            Message::Cover(key, picture) => self.covers.insert(key, picture),
            Message::Expand(room) => {
                let is_open = self.expanded.as_ref() == Some(&room);
                self.expanded = (!is_open).then_some(room);
            }
            Message::Set(setting) => return self.set(setting),
            Message::Renew(step) => return self.renew(step),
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

    fn released(&mut self) -> Task<Message> {
        if let Some(output) = self.dragging.take() {
            self.dials.let_go(&output, now_ms());
        }
        let search = if self.search.is_typed {
            // The field does not tell when a press elsewhere takes the focus from it.
            operation::is_focused(SEARCH).then(|is_focused| {
                if is_focused {
                    Task::none()
                } else {
                    Task::done(Message::Searched)
                }
            })
        } else {
            Task::none()
        };
        Task::batch([search, self.seek_released()])
    }

    fn reported(&mut self, mut event: Event) {
        self.presses.hold(&mut event);
        self.told(event);
    }

    fn told(&mut self, event: Event) {
        if let Event::VolumeChanged { output, .. } = &event {
            self.dials.reported(output);
        }
        let before = self.state.profiles().clone();
        self.state = std::mem::take(&mut self.state).apply(event);
        for (id, old) in &before {
            let new = self.state.profiles().get(id);
            if new.is_none_or(|new| login(new) != login(old)) {
                self.shelves.forget(id);
            }
            if new.is_none() {
                self.prefs.searches.forget(id);
                self.remember();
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
        let is_mood =
            |page: &Page| matches!(page, Page::Made(made) if matches!(made.shelf, Shelf::Mood(_)));
        if is_mood(&page) && is_mood(&self.page) {
            // Going back leaves the moods, however many were looked at.
            self.page = page;
        } else if page != self.page {
            self.history.push(std::mem::replace(&mut self.page, page));
            if self.history.len() > HISTORY {
                self.history.remove(0);
            }
        }
        self.arrive()
    }

    pub(super) fn back(&mut self) -> Task<Message> {
        self.page = self.history.pop().unwrap_or(Page::Home);
        self.arrive()
    }

    fn arrive(&mut self) -> Task<Message> {
        self.menu = None;
        self.leave_search();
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
    pub(super) fn shelves_on(&self) -> Vec<Shelf> {
        let mut shelves = match &self.page {
            Page::Home => {
                let mixes = PERIODS.map(Shelf::Mix).into_iter();
                let mixes = mixes.filter(|mix| !HOME.contains(mix));
                HOME.into_iter().chain(mixes).collect()
            }
            Page::Library(shelf) => vec![shelf.clone()],
            Page::Open(entry) => vec![Shelf::of(&entry.uri)],
            Page::Made(made) => vec![made.shelf.clone()],
            _ => Vec::new(),
        };
        if self.chooses_playlist() && !shelves.contains(&Shelf::Playlists) {
            shelves.push(Shelf::Playlists);
        }
        shelves
    }

    pub(super) fn open_shelves(&mut self) -> Task<Message> {
        let Some(viewer) = self.viewer().cloned() else {
            return Task::none();
        };
        let shelves = self.shelves_on().into_iter();
        let missing: Vec<_> = shelves
            .filter(|shelf| self.shelves.open(&viewer, shelf, now_ms()))
            .collect();
        let load = |shelf| self.load(&viewer, shelf, 0);
        Task::batch(missing.into_iter().map(load))
    }

    pub(super) fn load_more(&mut self, shelf: Shelf) -> Task<Message> {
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

    fn loaded(
        &mut self,
        profile: &ProfileId,
        shelf: &Shelf,
        offset: u32,
        answer: Result<Answer, String>,
    ) -> Task<Message> {
        let is_stale = self
            .shelves
            .loaded(profile, shelf, offset, answer, now_ms());
        if is_stale {
            self.open_shelves()
        } else if *shelf == Shelf::Playlists {
            self.load_targets()
        } else {
            Task::none()
        }
    }

    fn type_search(&mut self, text: String) -> Task<Message> {
        self.search.generation += 1;
        self.search.text = text;
        self.search.is_typed = true;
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

    /// Nobody types any more.
    fn leave_search(&mut self) {
        if self.search.is_typed {
            self.keep_search();
        }
    }

    /// Remembers what is typed. Not while somebody still types: that would keep every beginning.
    fn keep_search(&mut self) {
        self.search.is_typed = false;
        let Some(viewer) = self.viewer().cloned() else {
            return;
        };
        if self.prefs.searches.remember(&viewer, &self.search.text) {
            self.remember();
        }
    }

    fn search_again(&mut self, text: String) -> Task<Message> {
        self.search.text = text;
        self.search.error = None;
        self.keep_search();
        self.look_up()
    }

    fn forget_search(&mut self, text: &str) -> Task<Message> {
        if let Some(viewer) = self.viewer().cloned() {
            self.prefs.searches.remove(&viewer, text);
            self.remember();
        }
        operation::focus(SEARCH)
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

    fn play_pause(&mut self) -> Task<Message> {
        let Some((room, output)) = self.leader().zip(self.output()) else {
            return self.ask_for_a_room();
        };
        let action = match room.playback.status {
            Status::Playing | Status::Loading | Status::Stalled => Action::Pause,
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
        let done = outcome(&action, room);
        let (id, shown) = self.presses.press(&self.state, &output, &action, now_ms());
        if let Some(event) = shown.filter(|_| self.link.can_change()) {
            self.told(event);
        }
        let command = self.link.clone().execute(output, action);
        Task::perform(command, move |answer| {
            Message::Done(id, answer.map(|()| done.clone()))
        })
    }

    fn move_in_queue(&mut self, from: usize, before: usize) -> Task<Message> {
        let place = |row: usize| NonZeroU32::new(u32::try_from(row).ok()?.checked_add(1)?);
        let places = place(from).zip(place(before));
        let queue = self.queue().filter(|queue| queue.can_rearrange());
        let (Some((position, before)), Some(queue)) = (places, queue) else {
            return Task::none();
        };
        let version = queue.version;
        let room = self.leader().map(|leader| leader.id.clone());
        let Some((room, after)) = room.zip(queue.rearranged(position, before)) else {
            return Task::none();
        };
        self.queue = Some((room.clone(), Ok(after)));
        self.queue_moves = self.queue_moves.wrapping_add(1);
        let action = Action::MoveInQueue {
            position,
            before,
            version,
        };
        self.execute(room, action)
    }

    fn rearrange(&mut self, shelf: &Shelf, from: usize, before: usize) -> Task<Message> {
        let Some(viewer) = self.viewer().cloned() else {
            return Task::none();
        };
        let change = self.shelves.rearrange(&viewer, shelf, from, before);
        self.send_change(&viewer, shelf, change)
    }

    pub(super) fn take_out(&mut self, shelf: &Shelf, track: &MediaUri) -> Task<Message> {
        let Some(viewer) = self.viewer().cloned() else {
            return Task::none();
        };
        let change = self.shelves.remove(&viewer, shelf, track);
        self.send_change(&viewer, shelf, change)
    }

    fn send_change(
        &self,
        profile: &ProfileId,
        shelf: &Shelf,
        change: Option<PlaylistChange>,
    ) -> Task<Message> {
        let Some(change) = change else {
            return Task::none();
        };
        let (profile, shelf) = (profile.clone(), shelf.clone());
        let version = self.link.clone().change_playlist(profile.clone(), change);
        Task::perform(version, move |version| {
            Message::PlaylistChanged(profile.clone(), shelf.clone(), version)
        })
    }

    fn playlist_changed(
        &mut self,
        profile: &ProfileId,
        shelf: &Shelf,
        version: Result<String, String>,
    ) -> Task<Message> {
        match version {
            Ok(version) => {
                let next = self.shelves.changed(profile, shelf, Some(version));
                // Something may have been added meanwhile.
                let open = self.open_shelves();
                Task::batch([self.send_change(profile, shelf, next), open])
            }
            Err(error) => {
                self.shelves.changed(profile, shelf, None);
                self.say(error);
                self.open_shelves()
            }
        }
    }

    /// Does `action` in the room that is in the player.
    fn act(&mut self, action: Action) -> Task<Message> {
        match self.output().map(|output| output.id.clone()) {
            Some(output) => self.execute(output, action),
            None => Task::none(),
        }
    }

    fn turn(&mut self, output: &OutputId, value: f32) -> Task<Message> {
        let volume = self.dials.turn(output, value, now_ms());
        self.send_volume(output, volume)
    }

    fn send_volume(&self, output: &OutputId, volume: Option<Volume>) -> Task<Message> {
        let Some(volume) = volume else {
            return Task::none();
        };
        let output = output.clone();
        let action = Action::SetVolume { volume };
        let command = self.link.clone().execute(output.clone(), action);
        Task::perform(command, move |sent| {
            Message::VolumeSent(output.clone(), sent)
        })
    }

    fn turned(&mut self, output: &OutputId, sent: Result<(), String>) -> Task<Message> {
        let next = self.dials.answered(output, sent.is_ok());
        if let Err(error) = sent {
            self.say(error);
        }
        self.send_volume(output, next)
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

    /// Shows the new position at once: a jump back to the old one looks broken.
    fn seek_to(&mut self, leader: OutputId, position_ms: u64) -> Task<Message> {
        let jump = |playback: &mut Playback| playback.position_ms = position_ms;
        if let Some(event) = foresee(&self.state, &leader, now_ms(), jump) {
            self.told(event);
        }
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
                let moves = self.queue_moves;
                Task::perform(self.link.clone().queue(output.clone()), move |queue| {
                    Message::QueueLoaded(moves, output.clone(), queue)
                })
            }
            _ => Task::none(),
        }
    }

    fn know_queue(&mut self, moves: u32, output: OutputId, queue: Result<Queue, String>) {
        if moves != self.queue_moves {
            return; // It still has the old order.
        }
        match queue {
            Err(error) if self.queue().is_some() => self.say(error),
            queue => self.queue = Some((output, queue)),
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

    pub(super) fn save(&mut self, uri: MediaUri, saved: bool) -> Task<Message> {
        let Some(viewer) = self.viewer().cloned() else {
            return Task::none();
        };
        if self.playing_uri().as_ref() == Some(&uri) {
            self.heart = Some((viewer.clone(), uri.clone(), saved));
        }
        self.shelves.saved(&viewer, &uri, saved);
        let save = self.link.clone().save(viewer.clone(), uri.clone(), saved);
        let save = Task::perform(save, move |done| {
            Message::Hearted(viewer.clone(), uri.clone(), done)
        });
        Task::batch([save, self.open_shelves()])
    }

    fn hearted(
        &mut self,
        profile: &ProfileId,
        uri: &MediaUri,
        done: Result<(), String>,
    ) -> Task<Message> {
        let Err(error) = done else {
            return Task::none();
        };
        self.say(error);
        // The list shows what did not happen.
        self.shelves.saved(profile, uri, true);
        Task::batch([self.open_shelves(), self.ask_heart()])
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
                let most = match (&self.page, &shelf) {
                    (Page::Home, Shelf::Mix(_)) if !HOME.contains(&shelf) => 0,
                    (Page::Home, Shelf::Mix(_)) => MOST_PLAYED,
                    _ => usize::MAX,
                };
                let tracks = list.tracks.iter().take(most);
                urls.extend(tracks.map(|item| (item.art_url.as_ref(), Row)));
                let entries = list.entries.iter();
                urls.extend(entries.map(|entry| (entry.art_url.as_ref(), Card)));
            }
        }
        let made: Vec<_> = match &self.page {
            Page::Home => self.mixes().into_iter().chain(self.stations()).collect(),
            Page::Made(made) => vec![made.clone()],
            _ => Vec::new(),
        };
        let made: Vec<_> = made.iter().map(|made| self.art_of(made)).collect();
        urls.extend(made.iter().map(|url| (url.as_ref(), Card)));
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
        if let Some((menu, _)) = &self.menu {
            let subject = &menu.subject;
            let size = art::Size::listed(subject.uri.kind());
            urls.push((subject.art_url.as_ref(), size));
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
                    self.dials.let_go(&output.id, now_ms());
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
            (key, _) if self.menu.is_some() => {
                if key == Key::Named(Named::Escape) {
                    self.menu = None;
                }
                Task::none()
            }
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
        self.dials.tick(now_ms());
        self.toast = self.toast.take().filter(|toast| toast.until > now);
    }

    pub(super) fn dress(&mut self) {
        self.look = Look::of(self.prefs.appearance.scheme(self.system));
        self.theme = self.look.theme();
    }

    pub(super) fn remember(&self) {
        let folder = self.folder.as_ref().filter(|_| self.link.can_change());
        if let Some(folder) = folder {
            self.prefs.save(&folder.join(PREFS));
        }
    }
}

fn scroll(list: &'static str, y: f32) -> Task<Message> {
    operation::scroll_by(list, operation::AbsoluteOffset { x: 0.0, y })
}

/// Changes when somebody logs in or out, maybe to another account.
fn login(profile: &Profile) -> Option<u64> {
    let since = profile.login_until.unwrap_or_default();
    profile.has_spotify.then_some(since)
}

#[cfg(test)]
mod tests;
