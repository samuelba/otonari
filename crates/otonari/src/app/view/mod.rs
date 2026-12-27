//! The window: where to go on the left, rooms on the right, the player below. Narrow windows keep
//! one of them at a time.

mod agent;
mod computer;
mod lists;
mod menu;
mod pages;
mod player;
mod release;
mod rooms;
mod settings;

use iced::widget::{Column, Row, button, column, container, row, space, stack, svg};
use iced::{Alignment, Element, Length, Padding};
use otonari_core::client::Shelf;
use otonari_design::{breakpoint, radius, space as gap};

use super::icon::Icon;
use super::pointed::pointed;
use super::{App, CONTENT, Message, Page, widget};
use pages::SHELVES;

type View<'a> = Element<'a, Message>;

const SIDEBAR: f32 = 208.0;
const RAIL: f32 = 68.0;
const PANEL: f32 = 320.0;
const GLYPH: f32 = 20.0;
/// How high a part of the library is in the sidebar.
const SHORTCUT: f32 = 36.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Layout {
    Phone,
    Tablet,
    Desktop,
}

impl App {
    pub(super) fn view(&self) -> View<'_> {
        let look = self.look;
        let content = if self.setup.open {
            self.first_start()
        } else if self.page == Page::Playing {
            self.playing_page()
        } else {
            self.shell()
        };
        let content = container(content)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| look.plain(look.background));
        let toast = self.toast.as_ref().map(|_| self.toast());
        pointed(
            stack![content, self.menu(), toast],
            |message, at| match message {
                Message::Offer(subject, _) => Message::Offer(subject, at),
                message => message,
            },
        )
    }

    fn layout(&self) -> Layout {
        if self.size.width >= breakpoint::DESKTOP {
            Layout::Desktop
        } else if self.size.width >= breakpoint::TABLET {
            Layout::Tablet
        } else {
            Layout::Phone
        }
    }

    /// The space around the content.
    fn margin(&self) -> f32 {
        if self.layout() == Layout::Phone {
            gap::L
        } else {
            gap::XL
        }
    }

    /// How wide the content of a page is.
    fn width(&self) -> f32 {
        let beside = match self.layout() {
            Layout::Phone => 0.0,
            Layout::Tablet => RAIL,
            Layout::Desktop => SIDEBAR + PANEL,
        };
        (self.size.width - beside - 2.0 * self.margin()).max(200.0)
    }

    fn shell(&self) -> View<'_> {
        let page = self.page();
        let shell: View<'_> = match self.layout() {
            Layout::Phone => column![page, self.mini_player(), self.tabs()].into(),
            Layout::Tablet => column![
                row![self.sidebar(false), page].height(Length::Fill),
                self.player_bar()
            ]
            .into(),
            Layout::Desktop => {
                let rooms = container(self.rooms(PANEL - 2.0 * gap::L))
                    .width(PANEL)
                    .height(Length::Fill);
                column![
                    row![self.sidebar(true), page, rooms].height(Length::Fill),
                    self.player_bar()
                ]
                .into()
            }
        };
        column![self.release_notice(), shell].into()
    }

    fn page(&self) -> View<'_> {
        let content = match &self.page {
            Page::Home | Page::Playing => self.home(),
            Page::Search => self.search_page(),
            Page::Library(shelf) => self.library(shelf),
            Page::Open(entry) => self.collection(entry),
            Page::Made(made) => self.made(made),
            Page::Rooms => self.rooms_page(),
            Page::Queue => self.queue_page(),
            Page::Settings => self.settings_page(),
        };
        let margin = self.margin();
        let content = container(content)
            .padding(Padding::new(margin).bottom(gap::XXL))
            .width(Length::Fill);
        widget::scroll_named(CONTENT, content, self.look)
    }

    fn places(&self) -> Vec<(Icon, &'static str, Page, bool)> {
        let is_library = matches!(self.page, Page::Library(_) | Page::Open(_));
        let mut places = vec![
            (Icon::Home, "Home", Page::Home, self.page == Page::Home),
            (
                Icon::Search,
                "Search",
                Page::Search,
                self.page == Page::Search,
            ),
            (
                Icon::Library,
                "Library",
                Page::Library(Shelf::Liked),
                is_library,
            ),
        ];
        if self.layout() != Layout::Desktop {
            places.push((Icon::Rooms, "Rooms", Page::Rooms, self.page == Page::Rooms));
        }
        if self.layout() != Layout::Phone {
            places.push((Icon::Queue, "Queue", Page::Queue, self.page == Page::Queue));
        }
        places
    }

    /// The parts of the library, below it in the sidebar.
    fn shortcuts(&self) -> View<'_> {
        let look = self.look;
        let shortcuts = SHELVES.map(|(label, shelf)| {
            let page = Page::Library(shelf);
            let chosen = self.page == page;
            let ink = if chosen { look.text } else { look.muted };
            let line = widget::styled_line(label, 14.0, ink, widget::SEMIBOLD);
            button(container(line).center_y(Length::Fill))
                .width(Length::Fill)
                .height(SHORTCUT)
                .padding(Padding::from([0.0, gap::M]).left(gap::M + GLYPH + gap::M))
                .on_press(Message::Go(page))
                .style(move |_, status| look.ghost(status, chosen, radius::CONTROL))
                .into()
        });
        Column::with_children(shortcuts).into()
    }

    fn sidebar(&self, labels: bool) -> View<'_> {
        let look = self.look;
        // The shortcut is marked instead.
        let is_shelf = labels && matches!(self.page, Page::Library(_));
        let place = move |(icon, label, page, chosen): (Icon, &'static str, Page, bool)| {
            let ink = if chosen { look.text } else { look.muted };
            let glyph = widget::glyph(icon, GLYPH, ink);
            let line = widget::styled_line(label, 15.0, ink, widget::SEMIBOLD);
            let content: View<'_> = if labels {
                row![glyph, line]
                    .spacing(gap::M)
                    .align_y(Alignment::Center)
                    .into()
            } else {
                glyph
            };
            let control = button(container(content).center_y(Length::Fill))
                .width(if labels { Length::Fill } else { 44.0.into() })
                .height(44)
                .padding([0.0, gap::M])
                .on_press(Message::Go(page))
                .style(move |_, status| look.ghost(status, chosen && !is_shelf, radius::CONTROL));
            if labels {
                control.into()
            } else {
                widget::hint(control, label, look)
            }
        };
        let mut places = Column::new().spacing(gap::XS);
        for entry in self.places() {
            let is_library = matches!(entry.2, Page::Library(_));
            places = places.push(place(entry));
            if labels && is_library {
                places = places.push(self.shortcuts());
            }
        }
        let settings = place((
            Icon::Settings,
            "Settings",
            Page::Settings,
            self.page == Page::Settings,
        ));
        let name = labels.then(|| widget::styled_line("Otonari", 19.0, look.text, widget::BOLD));
        let brand = row![logo(28.0), name]
            .spacing(gap::M)
            .align_y(Alignment::Center);
        let people = labels.then(|| container(self.people()).padding(gap::S));
        let content = column![
            container(brand).padding(Padding::new(gap::S).bottom(gap::L)),
            widget::scroll(places, look),
            people,
            settings
        ]
        .spacing(gap::S);
        container(content)
            .width(if labels { SIDEBAR } else { RAIL })
            .height(Length::Fill)
            .padding(gap::M)
            .style(move |_| look.plain(look.surface[0]))
            .into()
    }

    /// Chooses whose library is shown, when there is a choice.
    fn people(&self) -> View<'_> {
        let look = self.look;
        let viewer = self.viewer();
        let profiles = self.state.profiles().values();
        let people: Vec<_> = profiles.filter(|person| person.has_spotify).collect();
        if people.len() < 2 {
            return space().into();
        }
        let pills = people.into_iter().map(|person| {
            let chosen = viewer == Some(&person.id);
            let name = widget::shorten(&person.name, 140.0, 13.0);
            widget::pill(name, chosen, look, Message::View(person.id.clone()))
        });
        column![
            widget::note("Library of", look),
            Row::with_children(pills)
                .spacing(gap::S)
                .wrap()
                .vertical_spacing(gap::S)
        ]
        .spacing(gap::S)
        .into()
    }

    fn tabs(&self) -> View<'_> {
        let look = self.look;
        let mut places = self.places();
        places.push((
            Icon::Settings,
            "Settings",
            Page::Settings,
            self.page == Page::Settings,
        ));
        let tabs = places.into_iter().map(|(icon, label, page, chosen)| {
            let ink = if chosen { look.accent_text } else { look.muted };
            let content = column![
                widget::glyph(icon, 20.0, ink),
                widget::line(label, 11.0, ink)
            ]
            .spacing(gap::XS)
            .align_x(Alignment::Center);
            button(container(content).center(Length::Fill))
                .width(Length::FillPortion(1))
                .height(56)
                .padding(0)
                .on_press(Message::Go(page))
                .style(move |_, status| look.ghost(status, false, 0.0))
                .into()
        });
        container(Row::with_children(tabs))
            .style(move |_| look.plain(look.surface[0]))
            .into()
    }

    fn toast(&self) -> View<'_> {
        let look = self.look;
        let text = self.toast.as_ref().map_or("", |toast| toast.text.as_str());
        let above = match (self.setup.open, self.layout()) {
            (true, _) => gap::XL,
            (_, Layout::Phone) => 136.0,
            _ => 104.0,
        };
        let content = button(iced::widget::text(text).size(14))
            .padding([gap::M, gap::L])
            .on_press(Message::DismissToast)
            .style(move |_, _| button::Style {
                background: Some(look.text.into()),
                text_color: look.background,
                border: iced::border::rounded(radius::CONTROL),
                ..button::Style::default()
            });
        container(container(content).max_width(560))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::End)
            .padding(Padding::new(gap::L).bottom(above))
            .into()
    }
}

fn logo<'a>(side: f32) -> View<'a> {
    let bytes = include_bytes!(
        "../../../../../packaging/icons/hicolor/scalable/apps/dev.samuelba.Otonari.svg"
    );
    svg(svg::Handle::from_memory(bytes.as_slice()))
        .width(side)
        .height(side)
        .into()
}
