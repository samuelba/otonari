//! Home, search, the library, what is in it, and the queue.

use std::num::NonZeroU32;

use iced::widget::{
    Column, Row, button, column, container, opaque, row, space, stack, text, text_input,
};
use iced::{Alignment, Length, Padding};
use otonari_core::client::{List, MOODS, Made, PERIODS, Shelf, Subject};
use otonari_core::{Action, Entry, Item, MediaKind, Mood, OutputId, Period, PlayMode};
use otonari_design::{radius, space as gap};

use super::super::icon::Icon;
use super::super::sortable::sortable;
use super::super::{App, CONTENT, MOST_PLAYED, Message, Page, SEARCH, art, widget};
use super::lists::Track;
use super::menu::{offer, with_menu};
use super::{Layout, View};

/// The parts of the library.
pub(super) const SHELVES: [(&str, Shelf); 4] = [
    ("Liked songs", Shelf::Liked),
    ("Playlists", Shelf::Playlists),
    ("Albums", Shelf::Albums),
    ("Favourite artists", Shelf::TopArtists),
];

/// How high an earlier search is.
const EARLIER: f32 = 44.0;

/// What is above a list.
struct Head<'a> {
    kind: &'a str,
    title: &'a str,
    subtitle: &'a str,
    cover: Option<View<'a>>,
    actions: View<'a>,
}

impl App {
    pub(super) fn home(&self) -> View<'_> {
        let look = self.look;
        let Some(viewer) = self.viewer() else {
            return self.nobody();
        };
        let greeting = format!("Hello, {}", self.name(viewer));
        let people = (self.layout() != Layout::Desktop).then(|| self.people());
        let trouble = self.shelves.home_trouble(self.viewer());
        let trouble = trouble.map(|error| self.trouble(error, Some(Message::Go(Page::Home))));
        let mut page = column![widget::title(greeting, look), people, trouble].spacing(gap::XL);
        for shelf in otonari_core::client::HOME {
            if let Some(section) = self.section(&shelf) {
                page = page.push(section);
            }
            if shelf == Shelf::Recent {
                let mixes = self.made_section("Top mixes", &self.mixes());
                let stations = self.made_section("Stations", &self.stations());
                let moods = column![widget::heading("Moods", look), self.moods(None)];
                page = page.push(moods.spacing(gap::M)).push(mixes).push(stations);
            }
        }
        page.into()
    }

    /// Those with songs.
    pub(in super::super) fn mixes(&self) -> Vec<Made> {
        let mix = |period| {
            let list = self.shelf(&Shelf::Mix(period))?;
            (!list.tracks.is_empty()).then(|| Made::mix(period, Some(list)))
        };
        PERIODS.into_iter().filter_map(mix).collect()
    }

    /// For the songs played the most.
    pub(in super::super) fn stations(&self) -> Vec<Made> {
        let songs = self.shelf(&Shelf::Mix(Period::default()));
        songs.map(Made::stations).unwrap_or_default()
    }

    fn made_section(&self, name: &'static str, all: &[Made]) -> Option<View<'_>> {
        let tiles = self.made_tiles(all);
        let content = column![widget::heading(name, self.look), tiles].spacing(gap::M);
        (!all.is_empty()).then(|| content.into())
    }

    fn moods(&self, current: Option<Mood>) -> View<'_> {
        let moods = MOODS.map(|mood| {
            let page = Page::Made(Made::mood(mood));
            let chosen = current == Some(mood);
            widget::pill(mood.name(), chosen, self.look, Message::Go(page))
        });
        let moods = Row::with_children(moods).spacing(gap::S);
        moods.wrap().vertical_spacing(gap::S).into()
    }

    fn section(&self, shelf: &Shelf) -> Option<View<'_>> {
        let look = self.look;
        let list = self.shelf(shelf)?;
        let (name, all) = match shelf {
            Shelf::Recent => ("Jump back in", None),
            Shelf::Playlists => ("Playlists", Some(Page::Library(Shelf::Playlists))),
            Shelf::Mix(_) => ("Played the most", None),
            _ => ("Favourite artists", None),
        };
        let content: View<'_> = if !list.entries.is_empty() {
            self.covers(list.entries.iter(), Some(1))
        } else if list.tracks.is_empty() {
            // An empty library needs no headings, and what went wrong is said once above.
            list.loading.then(|| widget::note("Loading…", self.look))?
        } else if *shelf == Shelf::Recent {
            self.recent(&list.tracks)
        } else {
            let tracks = list.tracks.iter().take(MOST_PLAYED);
            Column::with_children(tracks.map(|item| self.single(item))).into()
        };
        let all = all.map(|page| {
            button(text("See all").size(13).color(look.accent_text))
                .padding([gap::XS, gap::S])
                .on_press(Message::Go(page))
                .style(move |_, status| look.ghost(status, false, radius::CONTROL))
        });
        let head = row![
            widget::heading(name, look),
            space().width(Length::Fill),
            all
        ]
        .align_y(Alignment::Center);
        Some(column![head, content].spacing(gap::M).into())
    }

    /// The last tracks as wide tiles, each once.
    fn recent<'a>(&'a self, tracks: &'a [Item]) -> View<'a> {
        let look = self.look;
        let width = self.width();
        let min = 240.0;
        let columns = widget::columns(width, min);
        let mut seen: Vec<&Item> = Vec::new();
        for item in tracks {
            if item.uri.is_some() && !seen.iter().any(|other| other.uri == item.uri) {
                seen.push(item);
            }
        }
        let most = if columns == 1 { 4 } else { columns * 2 };
        #[allow(clippy::cast_precision_loss)] // a handful of columns
        let names = width / columns as f32 - 110.0;
        let tiles = seen.into_iter().take(most).map(|item| {
            let picture = self.covers.get(item.art_url.as_ref(), art::Size::Row);
            let picture = picture.map(|picture| picture.handle.clone());
            let ink = if self.is_playing(item.uri.as_ref()) {
                look.lamp_text
            } else {
                look.text
            };
            let title = widget::shorten(&item.title, names, 14.0);
            let artist = widget::shorten(&item.artist, names, 13.0);
            let content = row![
                widget::cover(picture, 52.0, false, look),
                column![
                    widget::styled_line(title, 14.0, ink, widget::SEMIBOLD),
                    widget::line(artist, 13.0, look.muted)
                ]
                .spacing(2)
            ]
            .spacing(gap::M)
            .align_y(Alignment::Center);
            let play =
                |uri: &otonari_core::MediaUri| Message::Play(vec![uri.clone()], PlayMode::Now);
            let tile = button(content)
                .width(Length::Fill)
                .padding(gap::S)
                .on_press_maybe(item.uri.as_ref().map(play))
                .style(move |_, status| {
                    let mut style = look.ghost(status, false, radius::CARD);
                    style.background.get_or_insert(look.surface[0].into());
                    style
                });
            with_menu(tile, Subject::track(item, None))
        });
        widget::tiles(tiles, width, min)
    }

    /// Instead of a library when nobody is logged in.
    fn nobody(&self) -> View<'_> {
        let look = self.look;
        if !self.connected {
            return widget::note("Loading…", look);
        }
        let content = column![
            widget::heading("Nobody is logged in to Spotify", look),
            widget::note(
                "Search and libraries need a login. Rooms can be controlled without one.",
                look
            ),
            widget::primary(
                Some(Icon::LogIn),
                "Log in",
                look,
                Some(Message::Go(Page::Settings))
            )
        ]
        .spacing(gap::M);
        container(content)
            .padding(gap::XL)
            .width(Length::Fill)
            .style(move |_| look.card())
            .into()
    }

    pub(super) fn search_page(&self) -> View<'_> {
        let look = self.look;
        if self.viewer().is_none() {
            return self.nobody();
        }
        let field = text_input(
            "Songs, artists, albums, playlists or a link",
            &self.search.text,
        )
        .id(SEARCH)
        .on_input(Message::Search)
        .on_submit(Message::Searched)
        .size(16)
        .padding([gap::M, gap::L])
        .style(move |_, status| look.input(status));
        let results = container(self.results())
            .padding(Padding::ZERO.top(gap::L))
            .width(Length::Fill);
        let offered = self.offered();
        let below: View<'_> = if offered.is_empty() {
            results.into()
        } else {
            #[allow(clippy::cast_precision_loss)] // a handful
            let height = EARLIER * offered.len() as f32 + 2.0 * gap::XS;
            // A stack is only as high as what is at its bottom.
            let results = row![results, space().height(height)];
            stack![results, self.earlier(offered)].into()
        };
        column![field, below].spacing(gap::S).into()
    }

    /// What was searched for before, on top of the results.
    fn earlier<'a>(&'a self, searches: Vec<&'a str>) -> View<'a> {
        let look = self.look;
        let rows = searches.into_iter().map(|text| {
            let shown = widget::shorten(text, self.width() - 110.0, 14.0);
            let content = row![
                widget::glyph(Icon::Earlier, 16.0, look.muted),
                widget::line(shown, 14.0, look.text)
            ];
            let content = content.spacing(gap::M).align_y(Alignment::Center);
            let again = button(container(content).center_y(Length::Fill))
                .width(Length::Fill)
                .height(EARLIER)
                .padding([0.0, gap::M])
                .on_press(Message::SearchAgain(text.to_owned()))
                .style(move |_, status| look.ghost(status, false, radius::CONTROL));
            let forget = Some(Message::ForgetSearch(text.to_owned()));
            let forget = widget::icon_button(Icon::Remove, "Forget it", look, look.muted, forget);
            row![again, forget].align_y(Alignment::Center).into()
        });
        let list = container(Column::with_children(rows))
            .width(Length::Fill)
            .padding(gap::XS)
            .style(move |_| look.floating());
        opaque(list)
    }

    fn results(&self) -> View<'_> {
        let look = self.look;
        if let Some(error) = &self.search.error {
            let again = Message::Search(self.search.text.clone());
            return self.trouble(error, Some(again));
        }
        let Some(found) = &self.search.results else {
            let hint = if self.search.loading {
                "Searching…"
            } else {
                "Find something to play."
            };
            return widget::note(hint, look);
        };
        let lists = [
            ("Artists", &found.artists),
            ("Albums", &found.albums),
            ("Playlists", &found.playlists),
        ];
        if found.tracks.is_empty() && lists.iter().all(|(_, list)| list.is_empty()) {
            let nothing = format!("Nothing found for “{}”.", self.search.text.trim());
            return widget::note(nothing, look);
        }
        let mut page = Column::new().spacing(gap::XL);
        if !found.tracks.is_empty() {
            let tracks = found.tracks.iter().take(6).map(|item| self.single(item));
            let songs = column![
                widget::heading("Songs", look),
                Column::with_children(tracks)
            ];
            page = page.push(songs.spacing(gap::S));
        }
        for (name, entries) in lists {
            if !entries.is_empty() {
                let covers = self.covers(entries.iter(), Some(1));
                page = page.push(column![widget::heading(name, look), covers].spacing(gap::M));
            }
        }
        page.into()
    }

    pub(super) fn library<'a>(&'a self, shelf: &'a Shelf) -> View<'a> {
        let look = self.look;
        if self.viewer().is_none() {
            return self.nobody();
        }
        let tabs = SHELVES.into_iter().map(|(name, tab)| {
            let chosen = tab == *shelf;
            widget::pill(name, chosen, look, Message::Go(Page::Library(tab)))
        });
        let list = self.shelf(shelf);
        let can_play = *shelf == Shelf::Liked && list.is_some_and(|list| !list.tracks.is_empty());
        let play = can_play.then(|| {
            let play = Message::PlayAll(Shelf::Liked);
            widget::primary(Some(Icon::Play), "Play", look, Some(play))
        });
        let head = row![
            widget::title("Library", look),
            space().width(Length::Fill),
            play
        ]
        .align_y(Alignment::Center);
        let people = (self.layout() != Layout::Desktop).then(|| self.people());
        column![
            head,
            people,
            Row::with_children(tabs)
                .spacing(gap::S)
                .wrap()
                .vertical_spacing(gap::S),
            self.contents(shelf, list)
        ]
        .spacing(gap::L)
        .into()
    }

    fn contents<'a>(&'a self, shelf: &Shelf, list: Option<&'a List>) -> View<'a> {
        let look = self.look;
        let Some(list) = list else {
            return widget::note("Loading…", look);
        };
        if !list.tracks.is_empty() {
            self.tracks_of(shelf, list)
        } else if !list.entries.is_empty() {
            let covers = self.covers(list.entries.iter(), None);
            column![covers, self.rest_of(shelf, list)].into()
        } else if list.error.is_some() {
            self.rest_of(shelf, list)
        } else if list.loading {
            widget::note("Loading…", look)
        } else {
            widget::note("There is nothing here yet.", look)
        }
    }

    /// An album or a playlist with its tracks, or an artist with their albums.
    pub(super) fn collection<'a>(&'a self, entry: &'a Entry) -> View<'a> {
        let look = self.look;
        let kind = entry.uri.kind();
        let is_artist = kind == MediaKind::Artist;
        let kind = match kind {
            MediaKind::Artist => "Artist",
            MediaKind::Playlist => "Playlist",
            _ => "Album",
        };
        let shelf = Shelf::of(&entry.uri);
        let play = (!is_artist).then(|| {
            let later = Message::Play(vec![entry.uri.clone()], PlayMode::Last);
            row![
                widget::primary(
                    Some(Icon::Play),
                    "Play",
                    look,
                    Some(Message::PlayAll(shelf.clone()))
                ),
                widget::icon_button(
                    Icon::PlayLast,
                    "Add to the queue",
                    look,
                    look.text,
                    Some(later)
                )
            ]
            .spacing(gap::S)
        });
        let more = Some(offer(Subject::entry(entry)));
        let more = widget::icon_button(Icon::More, "More", look, look.text, more);
        let head = Head {
            kind,
            title: &entry.title,
            subtitle: &entry.subtitle,
            cover: Some(self.head_cover(entry.art_url.as_ref(), is_artist)),
            actions: row![play, more].spacing(gap::S).into(),
        };
        let albums = is_artist.then(|| widget::heading("Albums", look));
        column![
            self.head(head),
            albums,
            self.contents(&shelf, self.shelf(&shelf))
        ]
        .spacing(gap::L)
        .into()
    }

    /// A mix or a station with its songs, or a mood with its playlists.
    pub(super) fn made<'a>(&'a self, made: &'a Made) -> View<'a> {
        let look = self.look;
        let list = self.shelf(&made.shelf);
        let has_songs = list.is_some_and(|list| !list.tracks.is_empty());
        let actions = has_songs.then(|| {
            let play = Message::PlayAll(made.shelf.clone());
            let keep = self.keeping.is_none().then(|| Message::Keep(made.clone()));
            row![
                widget::primary(Some(Icon::Play), "Play", look, Some(play)),
                widget::secondary(Some(Icon::Plus), "Save as a playlist", look, keep)
            ]
            .spacing(gap::S)
            .wrap()
            .vertical_spacing(gap::S)
        });
        let mood = match made.shelf {
            Shelf::Mood(mood) => Some(mood),
            _ => None,
        };
        let head = Head {
            kind: made.kind,
            title: &made.title,
            subtitle: &made.subtitle,
            cover: mood
                .is_none()
                .then(|| self.head_cover(self.art_of(made).as_ref(), false)),
            actions: row![actions].into(),
        };
        column![
            self.head(head),
            mood.map(|mood| self.moods(Some(mood))),
            self.contents(&made.shelf, list)
        ]
        .spacing(gap::L)
        .into()
    }

    /// The songs of a mix change, and somebody else has others.
    pub(in super::super) fn art_of(&self, made: &Made) -> Option<String> {
        match made.shelf {
            Shelf::Mix(period) => Made::mix(period, self.shelf(&made.shelf)).art_url,
            _ => made.art_url.clone(),
        }
    }

    fn head_side(&self) -> f32 {
        if self.width() < 480.0 { 112.0 } else { 184.0 }
    }

    fn head_cover(&self, url: Option<&String>, is_round: bool) -> View<'_> {
        let picture = self.covers.get(url, art::Size::Card);
        let picture = picture.map(|picture| picture.handle.clone());
        widget::cover(picture, self.head_side(), is_round, self.look)
    }

    fn head<'a>(&self, head: Head<'a>) -> View<'a> {
        let look = self.look;
        let subtitle =
            (!head.subtitle.is_empty()).then(|| text(head.subtitle).size(15).color(look.muted));
        let names = column![
            widget::note(head.kind, look),
            text(head.title)
                .size(if self.head_side() > 150.0 { 32 } else { 22 })
                .font(widget::BOLD),
            subtitle,
            space().height(gap::XS),
            head.actions
        ]
        .spacing(gap::S)
        .width(Length::Fill);
        let back = widget::icon_button(Icon::Back, "Back", look, look.text, Some(Message::Back));
        let about = row![head.cover, names]
            .spacing(gap::XL)
            .align_y(Alignment::Center);
        column![back, about].spacing(gap::L).into()
    }

    pub(super) fn queue_page(&self) -> View<'_> {
        let look = self.look;
        let room = self.leader();
        let name = room.map(|room| widget::note(format!("In {}", room.name), look));
        let clear = self.queue();
        let clear = clear.filter(|queue| !queue.items.is_empty() && !queue.read_only);
        let clear = clear.zip(room).map(|(_, room)| {
            let clear = Message::Do(room.id.clone(), Action::ClearQueue);
            widget::secondary(Some(Icon::Delete), "Clear", look, Some(clear))
        });
        let head = row![
            column![widget::title("Queue", look), name].width(Length::Fill),
            clear
        ]
        .align_y(Alignment::Center);
        column![head, self.queue_rows(CONTENT, self.width())]
            .spacing(gap::L)
            .into()
    }

    /// The queue of the chosen room.
    pub(in super::super) fn queue(&self) -> Option<&otonari_core::Queue> {
        let (room, queue) = self.queue.as_ref()?;
        let queue = queue.as_ref().ok()?;
        (*room == self.leader()?.id).then_some(queue)
    }

    fn queue_error(&self) -> Option<&String> {
        let (room, queue) = self.queue.as_ref()?;
        let error = queue.as_ref().err()?;
        (*room == self.leader()?.id).then_some(error)
    }

    /// Its rows, `width` wide, in the list that scrolls as `inside`.
    pub(super) fn queue_rows(&self, inside: &'static str, width: f32) -> View<'_> {
        let look = self.look;
        let Some(room) = self.leader() else {
            return widget::note("No room is chosen.", look);
        };
        if matches!(room.id, OutputId::Connect(_)) {
            return widget::note("This device does not show its queue here.", look);
        }
        if let Some(error) = self.queue_error() {
            return self.trouble(error, Some(Message::Go(self.page.clone())));
        }
        let Some(queue) = self.queue() else {
            return widget::note("Loading…", look);
        };
        if queue.items.is_empty() {
            return widget::note("The queue is empty.", look);
        }
        let can_change = !queue.read_only;
        let rows = (1..).zip(&queue.items).filter_map(|(index, item)| {
            let position = NonZeroU32::new(index)?;
            let version = queue.version;
            let go = Action::PlayFromQueue { position, version };
            let remove = Action::RemoveFromQueue { position, version };
            let track = Track {
                item,
                number: usize::try_from(index).ok(),
                on_press: can_change.then(|| Message::Do(room.id.clone(), go)),
                current: queue.current == Some(index),
                within: None,
            };
            let remove = Message::Do(room.id.clone(), remove);
            let extras = can_change.then_some((Icon::Remove, "Remove", remove));
            let extras = extras.into_iter().collect();
            Some(self.track_with(track, extras, width))
        });
        let coming = queue.on_their_way().map(|text| widget::note(text, look));
        if !queue.can_rearrange() {
            return Column::with_children(rows.chain(coming)).into();
        }
        let scroll = move |by| Message::Scroll(inside, by);
        sortable(rows, look, queue.version, Message::MoveInQueue, scroll)
    }
}
