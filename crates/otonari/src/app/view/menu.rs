//! The menu of a song, an album or a playlist.

use iced::widget::{Column, button, column, container, mouse_area, opaque, pin, row, space, text};
use iced::widget::{stack, text_input};
use iced::{Alignment, Length, Point};
use otonari_core::client::{Choice, Menu, Shelf, Stage, Subject};
use otonari_core::{Entry, MediaKind, PlayMode};
use otonari_design::{radius, space as gap};

use super::super::icon::Icon;
use super::super::menu::{NAME, Pick};
use super::super::{App, Message, art, widget};
use super::View;

const WIDTH: f32 = 288.0;
const ROW: f32 = 36.0;
const COVER: f32 = 44.0;
const HEAD: f32 = COVER + 2.0 * gap::S;
/// Longer lists scroll.
const LONGEST: f32 = 320.0;

/// Opens the menu of `subject`. Where it was asked for is filled in further out.
pub fn offer(subject: Subject) -> Message {
    Message::Offer(Box::new(subject), Point::ORIGIN)
}

/// Opens a menu with the other mouse button.
pub fn with_menu<'a>(content: impl Into<View<'a>>, subject: Option<Subject>) -> View<'a> {
    let content = content.into();
    match subject {
        Some(subject) => mouse_area(content).on_right_press(offer(subject)).into(),
        None => content,
    }
}

const fn icon(choice: Choice) -> Icon {
    match choice {
        Choice::Play(PlayMode::Now) => Icon::Play,
        Choice::Play(PlayMode::Next) => Icon::PlayNext,
        Choice::Play(PlayMode::Last) => Icon::PlayLast,
        Choice::Save => Icon::Heart,
        Choice::Unsave => Icon::HeartFilled,
        Choice::Station => Icon::Station,
        Choice::AddTo => Icon::AddTo,
        Choice::CopyIt => Icon::Plus,
        Choice::Rename => Icon::Rename,
        Choice::TakeOut => Icon::Remove,
        Choice::Delete => Icon::Delete,
        Choice::Share => Icon::Copy,
    }
}

impl App {
    /// Over everything else, next to where it was asked for.
    pub(super) fn menu(&self) -> Option<View<'_>> {
        let look = self.look;
        let (menu, at) = self.menu.as_ref()?;
        let (content, height) = match &menu.stage {
            Stage::Choices => self.choices(menu),
            Stage::Playlists => self.targets(menu),
            Stage::NewName(name) => self.naming(menu, name, "Make it"),
            Stage::OtherName(name) => self.naming(menu, name, "Rename"),
            Stage::Delete => self.deletion(),
        };
        let subject = &menu.subject;
        let kind = subject.uri.kind();
        let picture = self
            .covers
            .get(subject.art_url.as_ref(), art::Size::listed(kind));
        let picture = picture.map(|picture| picture.handle.clone());
        let names = WIDTH - COVER - 3.0 * gap::M;
        let title = widget::shorten(&subject.title, names, 14.0);
        let subtitle = widget::shorten(&subject.subtitle, names, 13.0);
        let head = row![
            widget::cover(picture, COVER, kind == MediaKind::Artist, look),
            column![
                widget::styled_line(title, 14.0, look.text, widget::SEMIBOLD),
                widget::line(subtitle, 13.0, look.muted)
            ]
            .spacing(2)
        ]
        .spacing(gap::M)
        .align_y(Alignment::Center);
        let head = container(head).height(HEAD).padding([gap::S, gap::S]);
        let card = container(column![head, content])
            .width(WIDTH)
            .padding(gap::XS)
            .style(move |_| look.floating());
        let height = height + HEAD + 2.0 * gap::XS;
        let fit = |at: f32, size: f32, room: f32| at.min(room - size - gap::S).max(gap::S);
        let place = Point::new(
            fit(at.x, WIDTH, self.size.width),
            fit(at.y, height, self.size.height),
        );
        let close = || Message::Menu(Pick::Close);
        let around = mouse_area(space().width(Length::Fill).height(Length::Fill))
            .on_press(close())
            .on_right_press(close());
        Some(opaque(stack![around, pin(opaque(card)).position(place)]))
    }

    fn choices(&self, menu: &Menu) -> (View<'_>, f32) {
        let kind = menu.subject.uri.kind();
        let choices = menu.choices();
        #[allow(clippy::cast_precision_loss)] // a handful
        let height = ROW * choices.len() as f32;
        let rows = choices.into_iter().map(|(choice, is_ready)| {
            let press = is_ready.then_some(Pick::Choose(choice));
            self.menu_row(icon(choice), choice.label(kind), press)
        });
        (Column::with_children(rows).into(), height)
    }

    fn menu_row<'a>(&self, icon: Icon, label: &'a str, press: Option<Pick>) -> View<'a> {
        let look = self.look;
        let ink = if press.is_some() {
            look.text
        } else {
            look.muted.scale_alpha(0.6)
        };
        let content = row![
            widget::glyph(icon, 16.0, ink),
            widget::line(label, 14.0, ink)
        ];
        let content = content.spacing(gap::M).align_y(Alignment::Center);
        button(container(content).center_y(Length::Fill))
            .width(Length::Fill)
            .height(ROW)
            .padding([0.0, gap::S])
            .on_press_maybe(press.map(Message::Menu))
            .style(move |_, status| look.ghost(status, false, radius::CONTROL))
            .into()
    }

    fn targets(&self, menu: &Menu) -> (View<'_>, f32) {
        let look = self.look;
        let new = Pick::Go(Stage::NewName(String::new()));
        let new = self.menu_row(Icon::Plus, "New playlist…", Some(new));
        let list = self.shelf(&Shelf::Playlists);
        let entries = list.map_or(&[][..], |list| &list.entries);
        let rows: Vec<_> = menu
            .targets(entries)
            .map(|entry| self.playlist_row(entry))
            .collect();
        #[allow(clippy::cast_precision_loss)] // not that many
        let height = (ROW * rows.len() as f32).min(LONGEST);
        let is_loading = list.is_none_or(|list| list.loading);
        let error = list.and_then(|list| list.error.as_deref());
        let again = error.map(|_| {
            let again = Pick::Go(Stage::Playlists);
            self.menu_row(Icon::Repeat, "Try again", Some(again))
        });
        let below = error.or(is_loading.then_some("Loading…"));
        let rows = container(widget::scroll(Column::with_children(rows), look)).height(height);
        let below = below.map(|text| container(widget::note(text, look)).padding(gap::S));
        let rest = match (error, is_loading) {
            // The sentence may take two lines.
            (Some(_), _) => 3.0 * ROW,
            (None, true) => ROW,
            (None, false) => 0.0,
        };
        let content = column![new, rows, below, again];
        (content.into(), ROW + height + rest)
    }

    fn playlist_row<'a>(&'a self, entry: &'a Entry) -> View<'a> {
        let look = self.look;
        let picture = self.covers.get(entry.art_url.as_ref(), art::Size::Card);
        let picture = picture.map(|picture| picture.handle.clone());
        let title = widget::shorten(&entry.title, WIDTH - 90.0, 14.0);
        let content = row![
            widget::cover(picture, 26.0, false, look),
            widget::line(title, 14.0, look.text)
        ];
        let content = content.spacing(gap::S).align_y(Alignment::Center);
        button(container(content).center_y(Length::Fill))
            .width(Length::Fill)
            .height(ROW)
            .padding([0.0, gap::S])
            .on_press(Message::Menu(Pick::AddTo(entry.clone())))
            .style(move |_, status| look.ghost(status, false, radius::CONTROL))
            .into()
    }

    fn naming<'a>(&'a self, menu: &Menu, name: &'a str, label: &'a str) -> (View<'a>, f32) {
        let look = self.look;
        let done = menu.named().map(|_| Message::Menu(Pick::Name));
        let field = text_input("Name of the playlist", name)
            .id(NAME)
            .on_input(|text| Message::Menu(Pick::Write(text)))
            .on_submit_maybe(done.clone())
            .size(14)
            .padding(gap::S)
            .style(move |_, status| look.input(status));
        let content = column![
            field,
            self.answers(widget::primary(None, label, look, done))
        ];
        let content = container(content.spacing(gap::M)).padding(gap::S);
        (content.into(), 106.0)
    }

    fn deletion(&self) -> (View<'_>, f32) {
        let look = self.look;
        let question = "It disappears from every device. Spotify can bring it back for 90 days, \
            on its website.";
        let delete = Some(Message::Menu(Pick::Delete));
        let delete = widget::secondary(Some(Icon::Delete), "Delete", look, delete);
        let content = column![
            text(question).size(13).color(look.muted),
            self.answers(delete)
        ];
        let content = container(content.spacing(gap::M)).padding(gap::S);
        (content.into(), 130.0)
    }

    fn answers<'a>(&self, yes: View<'a>) -> View<'a> {
        let no = Some(Message::Menu(Pick::Close));
        let no = widget::secondary(None, "Cancel", self.look, no);
        let answers = row![space().width(Length::Fill), no, yes];
        answers.spacing(gap::S).into()
    }

    /// Opens the menu of what plays.
    pub(super) fn playing_menu(&self) -> Option<View<'_>> {
        let look = self.look;
        let item = self.item()?;
        self.viewer()?;
        let subject = Subject::track(item, None)?;
        let is_song = matches!(subject.uri.kind(), MediaKind::Track | MediaKind::Episode);
        let press = Some(offer(subject));
        is_song.then(|| widget::icon_button(Icon::More, "More", look, look.muted, press))
    }
}
