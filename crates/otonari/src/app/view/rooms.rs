//! Rooms are windows at night: the light is on where music plays.

use std::num::NonZeroU16;

use iced::mouse::Interaction;
use iced::widget::{Column, Row, column, container, mouse_area, row, space};
use iced::{Alignment, Length};
use otonari_core::client::hint;
use otonari_core::{Action, Output, OutputId, Status};
use otonari_design::space as gap;

use super::super::icon::Icon;
use super::super::{App, Message, art, widget};
use super::View;

const SLEEP: [u16; 4] = [15, 30, 60, 90];

impl App {
    /// All rooms, for the side of a wide window.
    pub(super) fn rooms(&self, width: f32) -> View<'_> {
        let content = column![widget::heading("Rooms", self.look), self.windows(width, 1)]
            .spacing(gap::L)
            .padding(gap::L);
        widget::scroll(content, self.look)
    }

    pub(super) fn rooms_page(&self) -> View<'_> {
        let columns = widget::columns(self.width(), 300.0);
        #[allow(clippy::cast_precision_loss)] // a handful of columns
        let count = columns as f32;
        let width = (self.width() - gap::L * (count - 1.0)) / count;
        column![
            widget::title("Rooms", self.look),
            self.windows(width, columns)
        ]
        .spacing(gap::L)
        .into()
    }

    fn windows(&self, width: f32, columns: usize) -> View<'_> {
        let look = self.look;
        let outputs = self.state.by_name();
        if outputs.is_empty() {
            let text = if self.connected {
                "No speakers yet. Otonari keeps looking for them in your network."
            } else {
                "Looking for speakers…"
            };
            return widget::note(text, look);
        }
        let leaders = outputs.into_iter().filter(|output| {
            let leader = self.state.leader(&output.id);
            leader.is_some_and(|leader| leader.id == output.id)
        });
        let (rooms, devices): (Vec<_>, Vec<_>) =
            leaders.partition(|output| !matches!(output.id, OutputId::Connect(_)));
        let list = |outputs: Vec<&Output>| -> View<'_> {
            // Whole columns, so that an open window does not leave a gap beside it.
            let stacks = (0..columns).map(|column| {
                let outputs = outputs.iter().skip(column).step_by(columns);
                let windows = outputs.map(|output| self.window(&output.id, width));
                let stack = Column::with_children(windows).spacing(gap::M);
                stack.width(Length::FillPortion(1)).into()
            });
            Row::with_children(stacks).spacing(gap::L).into()
        };
        let devices = (!devices.is_empty()).then(|| {
            column![
                widget::note("Other devices, through Spotify Connect", look),
                list(devices)
            ]
            .spacing(gap::M)
        });
        column![list(rooms), devices].spacing(gap::XL).into()
    }

    /// A group of rooms, or one by itself.
    fn window(&self, leader: &OutputId, width: f32) -> View<'_> {
        let look = self.look;
        let group = self.state.group(leader);
        let Some(first) = group.first().copied() else {
            return space().into();
        };
        let playback = &first.playback;
        let is_lit = playback.status == Status::Playing;
        let chosen = self.target().and_then(|room| self.state.leader(&room.id));
        let is_chosen = chosen.is_some_and(|room| room.id == *leader);
        let is_open = self.expanded.as_ref() == Some(leader);
        let inner = width - 2.0 * gap::L;
        let names: Vec<_> = group.iter().map(|room| room.name.as_str()).collect();
        let name = widget::shorten(&names.join(" + "), inner - 90.0, 16.0);
        let (icon, label) = if is_open {
            (Icon::Up, "Less")
        } else {
            (Icon::Down, "More")
        };
        let more = (!matches!(leader, OutputId::Connect(_))).then(|| {
            let expand = Message::Expand(leader.clone());
            widget::icon_button(icon, label, look, look.muted, Some(expand))
        });
        let head = row![
            widget::window_mark(is_lit, self.prefs.still_bars, look),
            container(widget::styled_line(name, 16.0, look.text, widget::SEMIBOLD))
                .width(Length::Fill),
            more
        ]
        .spacing(gap::M)
        .height(widget::CONTROL)
        .align_y(Alignment::Center);
        let volumes = group
            .iter()
            .map(|room| self.volume_of(room, group.len() > 1));
        let open = is_open.then(|| self.more_of(first, &group));
        let content = column![
            head,
            self.heard_in(first, inner),
            Column::with_children(volumes).spacing(gap::XS),
            open
        ]
        .spacing(gap::S);
        let card = container(content)
            .padding(gap::L)
            .width(Length::Fill)
            .style(move |_| look.window(is_lit, is_chosen));
        mouse_area(card)
            .interaction(Interaction::Pointer)
            .on_press(Message::Choose(leader.clone()))
            .into()
    }

    fn heard_in(&self, room: &Output, width: f32) -> View<'_> {
        let look = self.look;
        let playback = &room.playback;
        let Some(item) = playback.item.as_ref() else {
            return widget::line("Quiet", 13.0, look.muted);
        };
        let is_playing = playback.status.is_on();
        let action = if is_playing {
            Action::Pause
        } else {
            Action::Resume
        };
        let picture = self.covers.get(item.art_url.as_ref(), art::Size::Row);
        let picture = picture.map(|picture| picture.handle.clone());
        let names = width - 2.0 * 44.0 - 2.0 * gap::M;
        let title = widget::shorten(&item.title, names, 14.0);
        let artist = widget::shorten(&item.artist, names, 13.0);
        let heard = row![
            widget::cover(picture, 44.0, false, look),
            column![
                widget::styled_line(title, 14.0, look.text, widget::SEMIBOLD),
                widget::line(artist, 13.0, look.muted)
            ]
            .spacing(2)
            .width(Length::Fill),
            widget::room_play_button(
                is_playing,
                self.share(room),
                36.0,
                look,
                Some(Message::Do(room.id.clone(), action))
            )
        ]
        .spacing(gap::M)
        .align_y(Alignment::Center);
        let hint = hint(room).map(|text| widget::note(text, look));
        column![heard, hint].spacing(gap::S).into()
    }

    fn volume_of(&self, room: &Output, named: bool) -> View<'_> {
        let look = self.look;
        let name = named.then(|| {
            let name = widget::shorten(&room.name, 84.0, 13.0);
            container(widget::line(name, 13.0, look.muted)).width(84)
        });
        row![name, self.volume_control(room)]
            .spacing(gap::S)
            .align_y(Alignment::Center)
            .into()
    }

    pub(super) fn volume_control(&self, room: &Output) -> View<'_> {
        let look = self.look;
        let volume = self.volume(room);
        let (icon, label) = match (room.muted, volume < 34.0) {
            (true, _) => (Icon::Muted, "Unmute"),
            (false, true) => (Icon::Quiet, "Mute"),
            (false, false) => (Icon::Volume, "Mute"),
        };
        let mute = Action::SetMuted { muted: !room.muted };
        let id = room.id.clone();
        let color = if room.muted {
            look.muted
        } else {
            look.accent_text
        };
        row![
            widget::icon_button(
                icon,
                label,
                look,
                look.muted,
                Some(Message::Do(room.id.clone(), mute))
            ),
            widget::level(
                volume,
                look,
                color,
                move |value| Message::VolumeMoved(id.clone(), value),
                Message::Released
            ),
            container(widget::line(format!("{volume:.0}"), 12.0, look.muted)).align_right(26)
        ]
        .spacing(gap::XS)
        .align_y(Alignment::Center)
        .into()
    }

    /// Grouping, crossfade, the sleep timer, and whose music it is.
    fn more_of(&self, leader: &Output, group: &[&Output]) -> View<'_> {
        let look = self.look;
        let rooms = self.state.by_name().into_iter();
        let rooms =
            rooms.filter(|room| matches!(room.id, OutputId::Sonos(_)) && room.id != leader.id);
        let members = rooms.map(|room| {
            let is_member = group.iter().any(|member| member.id == room.id);
            let action = if is_member {
                Action::Leave
            } else {
                Action::Join {
                    leader: leader.id.clone(),
                }
            };
            let name = widget::shorten(&room.name, 160.0, 13.0);
            let mark = if is_member { "×" } else { "+" };
            let press = Message::Do(room.id.clone(), action);
            widget::pill(format!("{mark} {name}"), is_member, look, press)
        });
        let members: Vec<_> = members.collect();
        let can_group = matches!(leader.id, OutputId::Sonos(_)) && !members.is_empty();
        let together = can_group.then(|| choices("Together with", members, self));
        let id = &leader.id;
        let crossfade = leader.playback.crossfade.map(|is_on| {
            let pills = [("On", true), ("Off", false)].map(|(label, crossfade)| {
                let press = Message::Do(id.clone(), Action::SetCrossfade { crossfade });
                widget::pill(label, is_on == crossfade, look, press)
            });
            choices("Crossfade", pills.into(), self)
        });
        let sleep = SLEEP.iter().filter_map(|minutes| {
            let minutes = NonZeroU16::new(*minutes)?;
            let start = Action::StartSleepTimer { minutes };
            let label = format!("{minutes} min");
            Some(widget::pill(
                label,
                false,
                look,
                Message::Do(id.clone(), start),
            ))
        });
        let stop = Message::Do(id.clone(), Action::CancelSleepTimer);
        let sleep = sleep.chain([widget::pill("Off", false, look, stop)]);
        let sleep = choices("Pause after", sleep.collect(), self);
        let account = leader.playback.profile.as_ref();
        let account = account.or(leader.default_profile.as_ref()).map(|person| {
            let text = format!("Plays from the account of {}", self.name(person));
            widget::note(text, look)
        });
        let cap = self.state.volume_cap(id).map(|cap| {
            let text = format!("No louder than {}", cap.percent());
            widget::note(text, look)
        });
        column![
            together,
            crossfade,
            sleep,
            column![account, cap].spacing(gap::XS)
        ]
        .spacing(gap::M)
        .into()
    }
}

fn choices<'a>(label: &'a str, pills: Vec<View<'a>>, app: &App) -> View<'a> {
    let pills = Row::with_children(pills)
        .spacing(gap::S)
        .wrap()
        .vertical_spacing(gap::S);
    column![widget::note(label, app.look), pills]
        .spacing(gap::S)
        .into()
}
