//! Tracks in rows, and albums, artists and playlists as covers.

use iced::widget::{Column, button, column, container, hover, row, sensor, space, text};
use iced::{Alignment, Length};
use otonari_core::client::{List, Made, Shelf, Subject, time};
use otonari_core::{Entry, Item, MediaKind, PlayMode};
use otonari_design::{radius, space as gap};

use super::super::icon::Icon;
use super::super::sortable::sortable;
use super::super::{App, CONTENT, Message, Page, art, widget};
use super::View;
use super::menu::{offer, with_menu};

const COVER: f32 = 42.0;
/// From here on there is room for the album.
const WIDE: f32 = 640.0;

/// What a row offers while the pointer is on it.
pub type Extra = (Icon, &'static str, Message);

/// The number of a track, and where it comes from when it is started.
pub struct Track<'a> {
    pub item: &'a Item,
    pub number: Option<usize>,
    pub on_press: Option<Message>,
    pub current: bool,
    /// The playlist it can be taken out of.
    pub within: Option<Shelf>,
}

/// A cover with its name.
struct Card<'a> {
    title: &'a str,
    subtitle: &'a str,
    art_url: Option<&'a String>,
    is_artist: bool,
    open: Page,
    play: Option<Message>,
    subject: Option<Subject>,
}

impl App {
    /// Rows for `items`, which play from the pressed one on.
    pub(super) fn tracks_of<'a>(&'a self, shelf: &Shelf, list: &'a List) -> View<'a> {
        let within = list.can_change().then(|| shelf.clone());
        let rows = list.tracks.iter().enumerate().map(|(index, item)| {
            let from_here = Message::PlayFrom(shelf.clone(), index);
            self.track(Track {
                item,
                number: Some(index + 1),
                on_press: item.uri.as_ref().map(|_| from_here),
                current: self.is_playing(item.uri.as_ref()),
                within: within.clone(),
            })
        });
        let rows: View<'a> = if list.can_change() {
            let shelf = shelf.clone();
            let put = move |from, before| Message::Rearrange(shelf.clone(), from, before);
            let scroll = |by| Message::Scroll(CONTENT, by);
            sortable(rows, self.look, list.edition(), put, scroll)
        } else {
            Column::with_children(rows).into()
        };
        column![rows, self.rest_of(shelf, list)].into()
    }

    /// A track by itself: only it plays.
    pub(super) fn single<'a>(&'a self, item: &'a Item) -> View<'a> {
        let play = |uri: &otonari_core::MediaUri| Message::Play(vec![uri.clone()], PlayMode::Now);
        self.track(Track {
            item,
            number: None,
            on_press: item.uri.as_ref().map(play),
            current: self.is_playing(item.uri.as_ref()),
            within: None,
        })
    }

    fn track<'a>(&'a self, track: Track<'a>) -> View<'a> {
        let extras = match &track.item.uri {
            Some(uri) => vec![
                (
                    Icon::PlayNext,
                    "Play next",
                    Message::Play(vec![uri.clone()], PlayMode::Next),
                ),
                (
                    Icon::PlayLast,
                    "Add to the queue",
                    Message::Play(vec![uri.clone()], PlayMode::Last),
                ),
            ],
            None => Vec::new(),
        };
        self.track_with(track, extras, self.width())
    }

    pub(super) fn track_with<'a>(
        &'a self,
        track: Track<'a>,
        extras: Vec<Extra>,
        width: f32,
    ) -> View<'a> {
        let look = self.look;
        let Track {
            item,
            number,
            on_press,
            current,
            within,
        } = track;
        let subject = Subject::track(item, within).filter(|_| self.viewer().is_some());
        let ink = if current { look.lamp_text } else { look.text };
        let number = number.map(|number| {
            let mark: View<'_> = if current {
                widget::glyph(Icon::Volume, 16.0, look.lamp_text)
            } else {
                text(number.to_string()).size(13).color(look.muted).into()
            };
            container(mark).center_x(32)
        });
        let picture = self.covers.get(item.art_url.as_ref(), art::Size::Row);
        let picture = picture.map(|picture| picture.handle.clone());
        let is_wide = width >= WIDE;
        let names = if is_wide {
            width * 0.5 - 110.0
        } else {
            width - 170.0
        };
        let names = names.max(80.0);
        let title = widget::shorten(&item.title, names, 15.0);
        let artist = widget::shorten(&item.artist, names, 13.0);
        let album = is_wide.then(|| {
            let album = widget::shorten(&item.album, width * 0.33, 13.0);
            container(widget::line(album, 13.0, look.muted)).width(Length::FillPortion(2))
        });
        let duration = item.duration_ms.map(time).unwrap_or_default();
        let content = row![
            number,
            widget::cover(picture, COVER, false, look),
            column![
                widget::styled_line(title, 15.0, ink, widget::SEMIBOLD),
                widget::line(artist, 13.0, look.muted)
            ]
            .spacing(2)
            .width(Length::FillPortion(3)),
            album,
            container(widget::line(duration, 13.0, look.muted)).align_right(48)
        ]
        .spacing(gap::M)
        .align_y(Alignment::Center);
        let control = button(content)
            .width(Length::Fill)
            .padding([7.0, gap::S])
            .on_press_maybe(on_press)
            .style(move |_, status| look.ghost(status, false, radius::CONTROL));
        let more = subject
            .clone()
            .map(|subject| (Icon::More, "More", offer(subject)));
        let extras: Vec<Extra> = extras.into_iter().chain(more).collect();
        if extras.is_empty() {
            return control.into();
        }
        let extras = extras.into_iter().map(|(icon, label, message)| {
            widget::icon_button(icon, label, look, look.text, Some(message))
        });
        let extras =
            container(iced::widget::Row::with_children(extras)).style(move |_| container::Style {
                border: iced::border::rounded(radius::PILL),
                ..look.plain(look.surface[1])
            });
        let extras = container(extras)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::End)
            .align_y(Alignment::Center)
            .padding([0.0, gap::XS]);
        with_menu(hover(control, extras), subject)
    }

    /// Loads the next part as soon as the end of the list is seen.
    pub(super) fn rest_of<'a>(&'a self, shelf: &Shelf, list: &'a List) -> View<'a> {
        let look = self.look;
        if let Some(error) = &list.error {
            let again = match list.next {
                Some(_) => Message::More(shelf.clone()),
                None => Message::Go(self.page.clone()),
            };
            return self.trouble(error, Some(again));
        }
        match list.following() {
            Some(next) => {
                let shelf = shelf.clone();
                let end = container(widget::note("Loading…", look)).padding(gap::L);
                sensor(end)
                    .key(next)
                    .anticipate(600)
                    .on_show(move |_| Message::More(shelf.clone()))
                    .into()
            }
            None => space().into(),
        }
    }

    pub(super) fn trouble<'a>(&self, error: &'a str, again: Option<Message>) -> View<'a> {
        let look = self.look;
        let again = again.map(|again| widget::secondary(None, "Try again", look, Some(again)));
        let content = row![
            widget::glyph(Icon::Warning, 18.0, look.danger),
            text(error).size(14).width(Length::Fill),
            again
        ]
        .spacing(gap::M)
        .align_y(Alignment::Center);
        container(content)
            .padding(gap::L)
            .width(Length::Fill)
            .style(move |_| look.card())
            .into()
    }

    /// Covers side by side. `rows` limits how many are shown.
    pub(super) fn covers<'a>(
        &'a self,
        entries: impl ExactSizeIterator<Item = &'a Entry>,
        rows: Option<usize>,
    ) -> View<'a> {
        let (min, columns, _) = self.grid();
        let shown = rows.map_or(entries.len(), |rows| rows * columns);
        let cards = entries.take(shown).map(|entry| {
            let is_artist = entry.uri.kind() == MediaKind::Artist;
            let play = Message::Play(vec![entry.uri.clone()], PlayMode::Now);
            self.card(Card {
                title: &entry.title,
                subtitle: &entry.subtitle,
                art_url: entry.art_url.as_ref(),
                is_artist,
                open: Page::Open(entry.clone()),
                play: (!is_artist).then_some(play),
                subject: Some(Subject::entry(entry)),
            })
        });
        widget::tiles(cards, self.width(), min)
    }

    /// Mixes or stations side by side: one row, or three where fewer fit.
    pub(super) fn made_tiles(&self, all: &[Made]) -> View<'_> {
        let (min, columns, _) = self.grid();
        let cards = all.iter().take(columns.max(3)).map(|made| {
            self.card(Card {
                title: &made.title,
                subtitle: &made.subtitle,
                art_url: made.art_url.as_ref(),
                is_artist: false,
                open: Page::Made(made.clone()),
                play: Some(Message::PlayAll(made.shelf.clone())),
                subject: None,
            })
        });
        widget::tiles(cards, self.width(), min)
    }

    /// How wide covers are at least, how many fit side by side, and how wide they are then.
    fn grid(&self) -> (f32, usize, f32) {
        let width = self.width();
        let min = if width < 480.0 { 130.0 } else { 156.0 };
        let columns = widget::columns(width, min);
        #[allow(clippy::cast_precision_loss)] // a handful of columns
        let count = columns as f32;
        (min, columns, (width - gap::L * (count - 1.0)) / count)
    }

    fn card(&self, card: Card<'_>) -> View<'_> {
        let look = self.look;
        let (.., side) = self.grid();
        let picture = self.covers.get(card.art_url, art::Size::Card);
        let picture = picture.map(|picture| picture.handle.clone());
        let title = widget::shorten(card.title, side, 14.0);
        let subtitle = widget::shorten(card.subtitle, side, 13.0);
        let cover = widget::cover(picture, side, card.is_artist, look);
        let more = card.subject.clone().map(|subject| {
            let more =
                widget::icon_button(Icon::More, "More", look, look.text, Some(offer(subject)));
            container(more).style(move |_| container::Style {
                border: iced::border::rounded(radius::PILL),
                ..look.plain(look.surface[1])
            })
        });
        let play = card
            .play
            .map(|play| widget::play_button(false, 44.0, look, Some(play)));
        let extras = row![more, space().width(Length::Fill), play].align_y(Alignment::End);
        let extras = container(extras).align_bottom(Length::Fill).padding(gap::S);
        let cover = hover(cover, extras);
        let content = column![
            cover,
            space().height(gap::XS),
            widget::styled_line(title, 14.0, look.text, widget::SEMIBOLD),
            (!subtitle.is_empty()).then(|| widget::line(subtitle, 13.0, look.muted))
        ]
        .spacing(gap::XS)
        .align_x(if card.is_artist {
            Alignment::Center
        } else {
            Alignment::Start
        });
        let control = button(content)
            .padding(0)
            .width(Length::Fill)
            .on_press(Message::Go(card.open))
            .style(move |_, _| button::Style::default());
        with_menu(control, card.subject)
    }
}
