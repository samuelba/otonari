//! Playing on this computer. Spotify's program does that, so somebody has to install it, get a key
//! for it and pair it first.

use iced::widget::{column, row, text};
use iced::{Alignment, Length};
use otonari_core::{LocalPlayer, LocalStage};
use otonari_design::space as gap;
use otonari_engine::soloist::DOWNLOAD;

use super::super::icon::Icon;
use super::super::settings::Setting;
use super::super::{App, Message, now_ms, widget};
use super::View;
use super::settings::{DAY, SOON, numbered};

/// Asks for the key in a terminal, so that it never passes through Otonari.
const KEY: &str = "soloist setup-api-key";
const NAME: &str = "Play on this computer";
const DEVICE: &str = "In Spotify on your phone or computer, choose “Otonari” where you choose the \
                      device to play on. Both have to be in the same network.";

const fn set(setting: Setting) -> Message {
    Message::Set(setting)
}

impl App {
    /// `None` while Otonari has not told whether it can play itself.
    pub(super) fn this_computer(&self) -> Option<View<'_>> {
        let look = self.look;
        let local = self.state.local()?;
        let is_on = local.stage != LocalStage::Off;
        let switch = widget::switch(NAME, is_on, look, |on| set(Setting::PlayHere(on)));
        let content = column![switch, is_on.then(|| self.stage(local))].spacing(gap::L);
        let explanation = "Music plays through Spotify Soloist, a program from Spotify. You \
                           install it yourself, and it needs Spotify Premium.";
        Some(self.section_card("This computer", Some(explanation), content))
    }

    fn stage(&self, local: &LocalPlayer) -> View<'_> {
        let look = self.look;
        match local.stage {
            LocalStage::Off | LocalStage::Starting | LocalStage::Unknown => {
                widget::note("Starting…", look)
            }
            LocalStage::NotInstalled => column![
                widget::note("Otonari notices when a step is done.", look),
                numbered("1", self.download("Install Soloist."), look),
                numbered("2", self.key_command(), look),
                numbered("3", text(DEVICE).size(14).into(), look)
            ]
            .spacing(gap::L)
            .into(),
            LocalStage::NoKey => column![
                widget::note("Soloist is installed. It still needs a key.", look),
                numbered("1", self.key_command(), look),
                numbered("2", text(DEVICE).size(14).into(), look)
            ]
            .spacing(gap::L)
            .into(),
            LocalStage::Unpaired => text(DEVICE).size(14).into(),
            LocalStage::Ready => self.plays_for(local),
            LocalStage::Expired => {
                self.download("This version of Soloist no longer works. Install the new one.")
            }
            LocalStage::Taken => self.trouble_here(
                "Soloist already runs, and Otonari cannot control it. Stop it, and Otonari starts \
                 its own.",
            ),
            LocalStage::Failed => self.trouble_here("Soloist does not run. Otonari keeps trying."),
        }
    }

    fn plays_for(&self, local: &LocalPlayer) -> View<'_> {
        let look = self.look;
        let days = local.until.map(|until| {
            let left = until.saturating_sub(now_ms() / 1000);
            left / DAY
        });
        let ends = days.filter(|days| *days < SOON).map(|days| {
            let days = match days {
                0 => "today".to_owned(),
                1 => "in 1 day".to_owned(),
                _ => format!("in {days} days"),
            };
            self.download(format!(
                "This version of Soloist stops working {days}. Install the new one."
            ))
        });
        let whose = match &local.profile {
            Some(person) => format!("Plays from the account of {}.", self.name(person)),
            None => "Plays from an account that Otonari does not know.".to_owned(),
        };
        let other = "For another account, choose “Otonari” in that person's Spotify.";
        let ready = row![
            widget::glyph(Icon::Done, 18.0, look.accent_text),
            column![text(whose).size(14), widget::note(other, look)]
                .spacing(gap::XS)
                .width(Length::Fill)
        ]
        .spacing(gap::M)
        .align_y(Alignment::Center);
        column![ready, ends].spacing(gap::L).into()
    }

    fn trouble_here(&self, words: &'static str) -> View<'_> {
        let look = self.look;
        row![
            widget::glyph(Icon::Warning, 18.0, look.danger),
            text(words).size(14).width(Length::Fill)
        ]
        .spacing(gap::M)
        .align_y(Alignment::Center)
        .into()
    }

    fn download(&self, words: impl Into<String>) -> View<'_> {
        let open = Some(set(Setting::OpenPage(DOWNLOAD)));
        row![
            text(words.into()).size(14).width(Length::Fill),
            widget::secondary(Some(Icon::External), "Get Soloist", self.look, open)
        ]
        .spacing(gap::M)
        .align_y(Alignment::Center)
        .into()
    }

    fn key_command(&self) -> View<'_> {
        let look = self.look;
        column![
            text("Get a key from Spotify, then enter it in a terminal with:").size(14),
            row![
                text(KEY)
                    .size(13)
                    .font(iced::Font::MONOSPACE)
                    .width(Length::Fill),
                widget::icon_button(
                    Icon::Copy,
                    "Copy",
                    look,
                    look.text,
                    Some(set(Setting::Copy(KEY.into())))
                )
            ]
            .align_y(Alignment::Center)
        ]
        .width(Length::Fill)
        .into()
    }
}
