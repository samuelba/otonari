//! Accounts, limits and looks. The first start walks through the same sections.

use iced::widget::{Column, Row, column, container, row, slider, space, text, text_input};
use iced::{Alignment, Length};
use otonari_core::{Output, OutputId, Profile};
use otonari_design::space as gap;

use super::super::icon::Icon;
use super::super::prefs::Appearance;
use super::super::settings::{DASHBOARD, Setting};
use super::super::style::Look;
use super::super::{App, Message, now_ms, widget};
use super::View;
use crate::desktop::login::REDIRECT;

const SOURCE: &str = "https://github.com/samuelba/otonari";
pub(super) const DAY: u64 = 24 * 60 * 60;
/// Spotify ends every login after half a year. This leaves time to notice.
pub(super) const SOON: u64 = 14;
const NARROW: f32 = 640.0;
const MOVING_BARS: &str = "Moving bars while a room plays";

const fn set(setting: Setting) -> Message {
    Message::Set(setting)
}

impl App {
    pub(super) fn first_start(&self) -> View<'_> {
        let look = self.look;
        let has_people = !self.state.profiles().is_empty();
        let (label, icon) = if has_people {
            ("Start listening", Some(Icon::Done))
        } else {
            ("Only control my rooms", None)
        };
        let finish = Some(set(Setting::Finish));
        let finish = if has_people {
            widget::primary(icon, label, look, finish)
        } else {
            widget::secondary(icon, label, look, finish)
        };
        let head = column![
            super::logo(64.0),
            widget::title("Welcome to Otonari", look),
            text("Music from Spotify, in every room, from everybody's own account.")
                .size(16)
                .color(look.muted)
        ]
        .spacing(gap::M);
        let has_client = self.setup.client_id.is_some();
        let content = column![
            head,
            self.spotify_app(),
            has_client.then(|| self.everybody()),
            has_people.then(|| self.sonos_accounts()),
            has_people.then(|| self.this_computer()).flatten(),
            finish
        ]
        .spacing(gap::XL)
        .max_width(720);
        let content = container(content)
            .center_x(Length::Fill)
            .padding(gap::XXL.min(self.margin() * 2.0));
        widget::scroll(content, look)
    }

    pub(super) fn settings_page(&self) -> View<'_> {
        column![
            widget::title("Settings", self.look),
            self.everybody(),
            self.owners(),
            self.sonos_accounts(),
            self.this_computer(),
            self.appearance(),
            self.spotify_app(),
            self.agent(),
            self.about()
        ]
        .spacing(gap::L)
        .max_width(760)
        .into()
    }

    pub(super) fn section_card<'a>(
        &self,
        name: &'a str,
        explanation: Option<&'a str>,
        content: impl Into<View<'a>>,
    ) -> View<'a> {
        let look = self.look;
        let head = column![
            widget::heading(name, look),
            explanation.map(|explanation| widget::note(explanation, look))
        ]
        .spacing(gap::XS);
        container(column![head, content.into()].spacing(gap::L))
            .padding(if self.width() < NARROW {
                gap::L
            } else {
                gap::XL
            })
            .width(Length::Fill)
            .style(move |_| look.card())
            .into()
    }

    fn spotify_app(&self) -> View<'_> {
        let look = self.look;
        let explanation = "Spotify asks everybody to bring their own app. It is free and takes a \
                           few minutes. Whoever creates it needs Spotify Premium.";
        let known = self.setup.client_id.as_ref();
        if let (Some(client), None) = (known, &self.setup.draft) {
            let start: String = client.chars().take(6).collect();
            let change = set(Setting::EditClientId);
            let content = row![
                widget::glyph(Icon::Done, 18.0, look.accent_text),
                text(format!("Client ID {start}…")).size(14),
                space().width(Length::Fill),
                widget::secondary(None, "Change", look, Some(change))
            ]
            .spacing(gap::M)
            .align_y(Alignment::Center);
            return self.section_card("Your Spotify app", None, content);
        }
        let draft = self.setup.draft.as_deref().unwrap_or_default();
        let step = move |number, content| numbered(number, content, look);
        let dashboard = set(Setting::OpenPage(DASHBOARD));
        let redirect = row![
            text(REDIRECT)
                .size(13)
                .font(iced::Font::MONOSPACE)
                .width(Length::Fill),
            widget::icon_button(
                Icon::Copy,
                "Copy",
                look,
                look.text,
                Some(set(Setting::Copy(REDIRECT.into())))
            )
        ]
        .align_y(Alignment::Center);
        let field = text_input("Client ID", draft)
            .on_input(|text| set(Setting::ClientId(text)))
            .on_submit(set(Setting::SaveClientId))
            .size(15)
            .padding([gap::S, gap::M])
            .style(move |_, status| look.input(status));
        let warning = known.map(|_| {
            let text = "Everybody has to log in again after a change.";
            widget::note(text, look)
        });
        let content = column![
            step(
                "1",
                row![
                    text("Create an app that uses the Web API.")
                        .size(14)
                        .width(Length::Fill),
                    widget::secondary(Some(Icon::External), "Open Spotify", look, Some(dashboard))
                ]
                .spacing(gap::M)
                .align_y(Alignment::Center)
                .into()
            ),
            step(
                "2",
                column![text("Enter this as a redirect URI:").size(14), redirect]
                    .width(Length::Fill)
                    .into()
            ),
            step(
                "3",
                text("Add everybody who listens under “User Management”.")
                    .size(14)
                    .into()
            ),
            step(
                "4",
                row![
                    field,
                    widget::primary(None, "Save", look, Some(set(Setting::SaveClientId)))
                ]
                .spacing(gap::S)
                .align_y(Alignment::Center)
                .into()
            ),
            warning
        ]
        .spacing(gap::L);
        self.section_card("Your Spotify app", Some(explanation), content)
    }

    fn everybody(&self) -> View<'_> {
        let look = self.look;
        let people = self.state.profiles().values();
        let people = people.map(|person| self.person(person));
        let add = set(Setting::AddPerson);
        let field = text_input("Name", &self.setup.name)
            .on_input(|name| set(Setting::PersonName(name)))
            .on_submit(add.clone())
            .size(15)
            .padding([gap::S, gap::M])
            .style(move |_, status| look.input(status));
        let can_add = !self.setup.name.trim().is_empty();
        let new = row![
            field,
            widget::secondary(Some(Icon::Plus), "Add", look, can_add.then_some(add))
        ]
        .spacing(gap::S)
        .align_y(Alignment::Center);
        let content = column![Column::with_children(people).spacing(gap::XL), new];
        self.section_card(
            "Who listens",
            Some("Everybody has their own library, and may have a volume limit."),
            content.spacing(gap::XL),
        )
    }

    fn person<'a>(&'a self, person: &'a Profile) -> View<'a> {
        let look = self.look;
        let id = || person.id.clone();
        let days = person
            .login_until
            .map(|until| until.saturating_sub(now_ms() / 1000) / DAY);
        let ends_soon = person.has_spotify && days.is_some_and(|days| days < SOON);
        let is_waiting = self
            .setup
            .login
            .as_ref()
            .is_some_and(|(who, _)| *who == person.id);
        let state = match (is_waiting, person.has_spotify, days) {
            (true, ..) => "Waiting for the browser…".to_owned(),
            (_, false, _) => "Not logged in to Spotify".to_owned(),
            (_, true, Some(days)) if ends_soon => {
                format!("Spotify ends this login in {days} days")
            }
            (_, true, Some(days)) => format!("Logged in to Spotify for {days} more days"),
            (_, true, None) => "Logged in to Spotify".to_owned(),
        };
        let can_log_in = self.setup.client_id.is_some();
        let log_in = |label| {
            let log_in = can_log_in.then(|| set(Setting::LogIn(id())));
            widget::primary(Some(Icon::LogIn), label, look, log_in)
        };
        let login: View<'_> = if is_waiting {
            widget::secondary(None, "Stop", look, Some(set(Setting::StopLogin)))
        } else if !person.has_spotify {
            log_in("Log in")
        } else if ends_soon {
            log_in("Log in again")
        } else {
            let log_out = Some(set(Setting::LogOut(id())));
            widget::icon_button(Icon::LogOut, "Log out", look, look.muted, log_out)
        };
        let ask = Some(set(Setting::AskRemove(Some(id()))));
        let remove = widget::icon_button(Icon::Delete, "Remove", look, look.muted, ask);
        let is_leaving = self.setup.removing.as_ref() == Some(&person.id);
        let confirm = is_leaving.then(|| {
            row![
                widget::note(format!("Remove {}?", person.name), look),
                widget::secondary(None, "Keep", look, Some(set(Setting::AskRemove(None)))),
                widget::secondary(
                    Some(Icon::Delete),
                    "Remove",
                    look,
                    Some(set(Setting::Remove(id())))
                )
            ]
            .spacing(gap::S)
            .align_y(Alignment::Center)
            .wrap()
        });
        let mark = if ends_soon { look.danger } else { look.muted };
        let names = column![
            text(&person.name).size(16).font(widget::SEMIBOLD),
            text(state).size(13).color(mark)
        ]
        .spacing(2)
        .width(Length::Fill);
        let head = row![
            widget::glyph(Icon::Person, 22.0, look.text),
            names,
            login,
            (!is_leaving).then_some(remove)
        ]
        .spacing(gap::S)
        .align_y(Alignment::Center);
        column![head, confirm, self.limit(person)]
            .spacing(gap::S)
            .into()
    }

    fn limit<'a>(&'a self, person: &'a Profile) -> View<'a> {
        let look = self.look;
        let id = person.id.clone();
        let switch = widget::switch(
            "Volume limit",
            person.volume_cap.is_some(),
            look,
            move |limited| set(Setting::Limit(id.clone(), limited)),
        );
        let level = person.volume_cap.map(|cap| {
            let moved = self.setup.limit.as_ref();
            let moved = moved.filter(|(who, _)| *who == person.id);
            let value = moved.map_or_else(|| f32::from(cap.percent()), |(_, value)| *value);
            let id = person.id.clone();
            let bar = slider(1.0..=100.0, value, move |value| {
                set(Setting::LimitMoved(id.clone(), value))
            })
            .step(1.0_f32)
            .on_release(set(Setting::LimitReleased))
            .style(move |_, status| look.slider(status, look.accent_text));
            let value = text(format!("{value:.0}")).size(13).color(look.muted);
            row![bar, container(value).align_right(26)]
                .spacing(gap::S)
                .align_y(Alignment::Center)
        });
        row![switch, level]
            .spacing(gap::L)
            .height(28)
            .align_y(Alignment::Center)
            .padding(iced::Padding::ZERO.left(30.0))
            .into()
    }

    /// Whose account plays in which room.
    fn owners(&self) -> View<'_> {
        let look = self.look;
        let rooms = self.state.by_name().into_iter();
        let rooms: Vec<_> = rooms
            .filter(|room| room.id != OutputId::Local)
            .map(|room| self.owner(room))
            .collect();
        let content: View<'_> = if rooms.is_empty() {
            widget::note("No rooms yet.", look)
        } else {
            Column::with_children(rooms).spacing(gap::L).into()
        };
        self.section_card(
            "Rooms",
            Some(
                "A room or device can belong to somebody. Then it always plays from their account \
                 and keeps their volume limit.",
            ),
            content,
        )
    }

    fn owner<'a>(&'a self, room: &'a Output) -> View<'a> {
        let look = self.look;
        let owner = room.default_profile.as_ref();
        let people = self.state.profiles().values().map(|person| {
            let choose = Setting::Owner(room.id.clone(), Some(person.id.clone()));
            let name = widget::shorten(&person.name, 140.0, 13.0);
            widget::pill(name, owner == Some(&person.id), look, set(choose))
        });
        let nobody = set(Setting::Owner(room.id.clone(), None));
        let nobody = widget::pill("Whoever is listening", owner.is_none(), look, nobody);
        let pills = Row::with_children([nobody].into_iter().chain(people))
            .spacing(gap::S)
            .wrap()
            .vertical_spacing(gap::S);
        let name = text(&room.name).size(15).font(widget::SEMIBOLD);
        if self.width() < NARROW {
            column![name, pills].spacing(gap::S).into()
        } else {
            row![container(name).width(180), pills]
                .spacing(gap::M)
                .align_y(Alignment::Center)
                .into()
        }
    }

    fn sonos_accounts(&self) -> View<'_> {
        let look = self.look;
        let label = if self.setup.searching {
            "Looking…"
        } else {
            "Find accounts"
        };
        let find = (!self.setup.searching).then(|| set(Setting::FindAccounts));
        let find = widget::secondary(Some(Icon::Search), label, look, find);
        let linked = self.setup.linked.values().map(|id| self.name(id));
        let linked: Vec<_> = linked.collect();
        let known = (!linked.is_empty() && self.setup.accounts.is_none()).then(|| {
            let text = format!("Linked: {}", linked.join(", "));
            widget::note(text, look)
        });
        let nothing = self.setup.accounts.as_ref().is_some_and(Vec::is_empty);
        let nothing = nothing.then(|| {
            let text = "No account found. In the Sonos app, add Spotify and save a playlist or an \
                        album from it to your favorites, then look again.";
            widget::note(text, look)
        });
        let accounts = self.setup.accounts.iter().flatten().map(|account| {
            let owner = self.setup.linked.get(&account.serial);
            let titles = account.favorites.iter().take(4).cloned();
            let titles = titles.collect::<Vec<_>>().join(", ");
            let people = self.state.profiles().values().map(|person| {
                let link = set(Setting::Link(person.id.clone(), account.serial));
                let is_guess = owner.is_none() && account.suggestion.as_ref() == Some(&person.id);
                let name = widget::shorten(&person.name, 140.0, 13.0);
                let name = if is_guess { format!("{name}?") } else { name };
                widget::pill(name, owner == Some(&person.id), look, link)
            });
            let pills = Row::with_children(people)
                .spacing(gap::S)
                .wrap()
                .vertical_spacing(gap::S);
            column![text(format!("The account with {titles}")).size(14), pills]
                .spacing(gap::S)
                .into()
        });
        let content = column![
            known,
            Column::with_children(accounts).spacing(gap::L),
            nothing,
            find
        ]
        .spacing(gap::L);
        self.section_card(
            "Spotify accounts in Sonos",
            Some(
                "Rooms play from the accounts that are added in the Sonos app. Say whose is whose. \
                 Looking for them makes no sound: Otonari puts a song into the queue of a quiet \
                 room and takes it out again.",
            ),
            content,
        )
    }

    fn appearance(&self) -> View<'_> {
        let choices = [
            ("Like the system", Appearance::System),
            ("Dark", Appearance::Dark),
            ("Light", Appearance::Light),
        ];
        let pills = choices.into_iter().map(|(name, appearance)| {
            let chosen = self.prefs.appearance == appearance;
            widget::pill(
                name,
                chosen,
                self.look,
                set(Setting::Appearance(appearance)),
            )
        });
        let pills = Row::with_children(pills)
            .spacing(gap::S)
            .wrap()
            .vertical_spacing(gap::S);
        let bars = widget::switch(MOVING_BARS, !self.prefs.still_bars, self.look, |on| {
            set(Setting::MovingBars(on))
        });
        self.section_card("Appearance", None, column![pills, bars].spacing(gap::L))
    }

    fn about(&self) -> View<'_> {
        let look = self.look;
        let source = Some(set(Setting::OpenPage(SOURCE)));
        let version = concat!("Otonari ", env!("CARGO_PKG_VERSION"), ", MIT license");
        let content = column![
            row![
                text(version).size(14).width(Length::Fill),
                widget::secondary(Some(Icon::External), "Source", look, source)
            ]
            .align_y(Alignment::Center),
            self.release_settings(),
            widget::note(
                "Not made or endorsed by Spotify or Sonos. Icons by Lucide.",
                look
            )
        ]
        .spacing(gap::L);
        self.section_card("About", None, content)
    }
}

pub(super) fn numbered<'a>(number: &'a str, content: View<'a>, look: Look) -> View<'a> {
    row![text(number).size(14).color(look.accent_text), content]
        .spacing(gap::M)
        .align_y(Alignment::Center)
        .into()
}
