//! What plays in the chosen room: the bar below, and the whole window for the cover.

use iced::widget::{button, column, container, row, slider, space};
use iced::{Alignment, Color, Length, Padding};
use otonari_core::client::{silence, time};
use otonari_core::{Action, MediaKind, OutputId, Repeat};
use otonari_design::{radius, space as gap};

use super::super::icon::Icon;
use super::super::{App, BESIDE, Message, Page, art, now_ms, widget};
use super::{Layout, View};

const BAR: f32 = 88.0;

impl App {
    pub(super) fn player_bar(&self) -> View<'_> {
        let look = self.look;
        let is_wide = self.layout() == Layout::Desktop;
        let side = if is_wide { 300.0 } else { 210.0 };
        let left = row![self.now(side - if is_wide { 80.0 } else { 0.0 }, 56.0)]
            .push(is_wide.then(|| self.heart_button()))
            .push(is_wide.then(|| self.playing_menu()).flatten())
            .align_y(Alignment::Center);
        let middle = column![self.controls(40.0), self.progress()]
            .align_x(Alignment::Center)
            .width(Length::Fill)
            .max_width(620);
        let volume = self.output().map(|room| {
            container(self.volume_control(room)).width(if is_wide { 190.0 } else { 150.0 })
        });
        let right = column![self.room_button(side - 60.0), volume].align_x(Alignment::End);
        let bar = row![
            container(left).width(side),
            container(middle).center_x(Length::Fill),
            container(right).align_right(side)
        ]
        .spacing(gap::L)
        .align_y(Alignment::Center);
        container(bar)
            .height(BAR)
            .width(Length::Fill)
            .align_y(Alignment::Center)
            .padding([0.0, gap::L])
            .style(move |_| look.plain(look.surface[0]))
            .into()
    }

    pub(super) fn mini_player(&self) -> View<'_> {
        let look = self.look;
        let Some(room) = self.leader() else {
            let choose = container(self.room_button(200.0)).center_x(Length::Fill);
            return choose.padding(gap::M).into();
        };
        let is_playing = room.playback.status.is_on();
        let next = Message::Do(room.id.clone(), Action::Next);
        let content = row![
            container(self.now(self.size.width - 146.0, 44.0)).width(Length::Fill),
            widget::room_play_button(
                is_playing,
                self.share(room),
                36.0,
                look,
                Some(Message::PlayPause)
            ),
            widget::icon_button(Icon::Next, "Next", look, look.text, Some(next))
        ]
        .spacing(gap::S)
        .align_y(Alignment::Center);
        container(content)
            .padding([gap::S, gap::M])
            .style(move |_| look.plain(look.surface[1]))
            .into()
    }

    /// The cover and the names. Opens the big view.
    fn now(&self, width: f32, side: f32) -> View<'_> {
        let look = self.look;
        let names = width - side - 3.0 * gap::M;
        let room = self.output().map_or("", |room| room.name.as_str());
        let content = match self.item() {
            Some(item) => {
                let picture = self.covers.get(item.art_url.as_ref(), art::Size::Row);
                let picture = picture.map(|picture| picture.handle.clone());
                let hint = self.leader().and_then(silence);
                let by = if self.layout() != Layout::Phone {
                    item.artist.clone()
                } else if let Some(hint) = hint {
                    hint
                } else {
                    format!("{room} · {}", item.artist)
                };
                let title = widget::shorten(&item.title, names, 14.0);
                let by = widget::shorten(&by, names, 13.0);
                row![
                    widget::cover(picture, side, false, look),
                    column![
                        widget::styled_line(title, 14.0, look.text, widget::SEMIBOLD),
                        widget::line(by, 13.0, look.muted)
                    ]
                    .spacing(2)
                ]
            }
            None => row![
                widget::cover(None, side, false, look),
                column![
                    widget::styled_line("Nothing plays", 14.0, look.text, widget::SEMIBOLD),
                    widget::line(widget::shorten(room, names, 13.0), 13.0, look.muted)
                ]
                .spacing(2)
            ],
        };
        button(content.spacing(gap::M).align_y(Alignment::Center))
            .padding(gap::XS)
            .on_press(Message::Go(Page::Playing))
            .style(move |_, status| look.ghost(status, false, radius::CONTROL))
            .into()
    }

    /// Which room it is. Leads to the others.
    fn room_button(&self, width: f32) -> View<'_> {
        let look = self.look;
        let output = self.output();
        let icon = match output.map(|output| &output.id) {
            Some(OutputId::Local) => Icon::Computer,
            Some(OutputId::Connect(_)) => Icon::Phone,
            Some(OutputId::Sonos(_)) | None => Icon::Speaker,
        };
        let name = output.map_or("Choose a room", |output| output.name.as_str());
        let others = self
            .leader()
            .map_or(0, |leader| self.state.group(&leader.id).len() - 1);
        let name = if others > 0 {
            format!("{name} + {others}")
        } else {
            name.to_owned()
        };
        let content = row![
            widget::glyph(icon, 16.0, look.accent_text),
            widget::line(widget::shorten(&name, width, 13.0), 13.0, look.accent_text)
        ]
        .spacing(gap::S)
        .align_y(Alignment::Center);
        button(content)
            .padding([gap::XS, gap::S])
            .on_press(Message::Go(Page::Rooms))
            .style(move |_, status| look.ghost(status, false, radius::CONTROL))
            .into()
    }

    fn heart_button(&self) -> View<'_> {
        let look = self.look;
        let uri = self.item().and_then(|item| item.uri.clone());
        let Some(uri) = uri.filter(|uri| uri.kind() == MediaKind::Track) else {
            return space().into();
        };
        let heart = self.heart.as_ref().filter(|(_, known, _)| *known == uri);
        let Some((_, _, is_saved)) = heart else {
            return space().into();
        };
        let (icon, label, color) = if *is_saved {
            (Icon::HeartFilled, "Remove from liked songs", look.lamp_text)
        } else {
            (Icon::Heart, "Add to liked songs", look.muted)
        };
        let press = Message::Heart(uri, !is_saved);
        widget::icon_button(icon, label, look, color, Some(press))
    }

    fn controls(&self, side: f32) -> View<'_> {
        let look = self.look;
        let Some(room) = self.leader() else {
            return widget::room_play_button(false, None, side, look, None);
        };
        let playback = &room.playback;
        let is_playing = playback.status.is_on();
        let act = |action| Some(Message::Do(room.id.clone(), action));
        let (icon, label, repeat) = match playback.repeat {
            Repeat::Off => (Icon::Repeat, "Repeat", Repeat::All),
            Repeat::All => (Icon::Repeat, "Repeat this song", Repeat::One),
            Repeat::One => (Icon::RepeatOne, "Do not repeat", Repeat::Off),
        };
        let shuffle = Action::SetShuffle {
            shuffle: !playback.shuffle,
        };
        row![
            widget::icon_switch(
                Icon::Shuffle,
                "Shuffle",
                playback.shuffle,
                look,
                Message::Do(room.id.clone(), shuffle)
            ),
            widget::icon_button(
                Icon::Previous,
                "Previous",
                look,
                look.text,
                act(Action::Previous)
            ),
            widget::room_play_button(
                is_playing,
                self.share(room),
                side,
                look,
                Some(Message::PlayPause)
            ),
            widget::icon_button(Icon::Next, "Next", look, look.text, act(Action::Next)),
            widget::icon_switch(
                icon,
                label,
                playback.repeat != Repeat::Off,
                look,
                Message::Do(room.id.clone(), Action::SetRepeat { repeat })
            )
        ]
        .spacing(gap::S)
        .align_y(Alignment::Center)
        .into()
    }

    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    fn progress(&self) -> View<'_> {
        let look = self.look;
        let playback = self.leader().map(|room| &room.playback);
        let duration = playback
            .and_then(|playback| playback.item.as_ref())
            .and_then(|item| item.duration_ms)
            .filter(|duration| *duration > 0);
        let Some((playback, duration)) = playback.zip(duration) else {
            return space().height(20).into();
        };
        if let Some(text) = self.leader().and_then(silence) {
            return widget::note(text, look);
        }
        let known = playback.position_at(now_ms()) as f32;
        let position = self.sought().unwrap_or(known);
        let bar = slider(0.0..=duration as f32, position, Message::Seeking)
            .step(1000.0_f32)
            .on_release(Message::Released)
            .style(move |_, status| look.slider(status, look.lamp_text));
        let time = |ms| widget::line(time(ms), 12.0, look.muted);
        row![
            container(time(position as u64)).align_right(46),
            bar,
            container(time(duration)).width(46)
        ]
        .spacing(gap::S)
        .height(20)
        .align_y(Alignment::Center)
        .into()
    }

    pub(super) fn playing_page(&self) -> View<'_> {
        let look = self.look;
        let art = self.item().and_then(|item| item.art_url.as_ref());
        let picture = self
            .covers
            .get(art, art::Size::Full)
            .or_else(|| self.covers.get(art, art::Size::Row));
        let tint: Option<Color> = picture.map(|picture| picture.tint);
        let has_queue = self.layout() == Layout::Desktop;
        let margin = self.margin();
        let column_width = if has_queue {
            self.size.width * 0.55 - margin
        } else {
            self.size.width - 2.0 * margin
        };
        let side = column_width
            .min(self.size.height - 358.0)
            .clamp(120.0, 560.0);
        let picture = picture.map(|picture| picture.handle.clone());
        let (title, artist) = self.item().map_or(("Nothing plays", ""), |item| {
            (item.title.as_str(), item.artist.as_str())
        });
        let below = side.max(300.0).min(column_width);
        let names = row![
            column![
                widget::styled_line(
                    widget::shorten(title, below - 90.0, 24.0),
                    24.0,
                    look.text,
                    widget::BOLD
                ),
                widget::line(
                    widget::shorten(artist, below - 90.0, 16.0),
                    16.0,
                    look.muted
                )
            ]
            .spacing(gap::XS)
            .width(Length::Fill),
            self.heart_button(),
            self.playing_menu()
        ]
        .align_y(Alignment::Center);
        let volume = self.output().map(|room| self.volume_control(room));
        let player = column![
            container(widget::cover(picture, side, false, look)).center_x(Length::Fill),
            names,
            self.progress(),
            container(self.controls(56.0)).center_x(Length::Fill),
            volume
        ]
        .spacing(gap::L)
        .width(below);
        let head = row![
            widget::icon_button(Icon::Down, "Close", look, look.text, Some(Message::Back)),
            container(self.room_button(200.0)).center_x(Length::Fill),
            widget::icon_button(
                Icon::Queue,
                "Queue",
                look,
                look.text,
                Some(Message::Go(Page::Queue))
            )
        ]
        .align_y(Alignment::Center);
        let queue = has_queue.then(|| {
            let width = self.size.width * 0.45 - margin - gap::XL;
            let rows =
                container(self.queue_rows(BESIDE, width)).padding(Padding::ZERO.right(gap::L));
            column![
                widget::heading("Queue", look),
                widget::scroll_named(BESIDE, rows, look)
            ]
            .spacing(gap::M)
            .width(Length::FillPortion(45))
        });
        let content = row![
            container(player)
                .center_x(Length::FillPortion(55))
                .center_y(Length::Fill),
            queue
        ]
        .spacing(gap::XL)
        .height(Length::Fill);
        container(column![head, content].spacing(gap::M))
            .padding(margin)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| look.backdrop(tint))
            .into()
    }
}
