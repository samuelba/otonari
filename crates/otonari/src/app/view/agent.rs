//! The way in for an AI agent.

use iced::widget::{column, container, row, text};
use iced::{Alignment, Length};
use otonari_core::api::AGENT_RISK;
use otonari_design::space as gap;

use super::super::icon::Icon;
use super::super::settings::Setting;
use super::super::{App, Message, widget};
use super::View;

const NAME: &str = "Let an agent choose the music";

impl App {
    pub(super) fn agent(&self) -> View<'_> {
        let look = self.look;
        let is_on = self.door.is_some();
        let switch = widget::switch(NAME, is_on, look, |on| Message::Set(Setting::Agent(on)));
        let risk = row![
            widget::glyph(Icon::Warning, 18.0, look.danger),
            container(widget::note(AGENT_RISK, look)).width(Length::Fill)
        ]
        .spacing(gap::M);
        let content = column![risk, switch, is_on.then(|| self.agent_command())];
        self.section_card(
            "AI agent",
            Some(
                "Your own AI agent on this computer can play music while Otonari is open. It sees \
                 everybody's library, and volume limits count for it too.",
            ),
            content.spacing(gap::L),
        )
    }

    fn agent_command(&self) -> View<'_> {
        let look = self.look;
        let command = &self.setup.agent_command;
        let copy = Message::Set(Setting::Copy(command.clone().into()));
        column![
            text("To connect Claude Code, enter this in a terminal:").size(14),
            row![
                text(command)
                    .size(13)
                    .font(iced::Font::MONOSPACE)
                    .width(Length::Fill),
                widget::icon_button(Icon::Copy, "Copy", look, look.text, Some(copy))
            ]
            .align_y(Alignment::Center),
            widget::note("Other agents start the part after the two dashes.", look)
        ]
        .into()
    }
}
