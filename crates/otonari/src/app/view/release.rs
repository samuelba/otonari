//! Tells about a newer Otonari.

use iced::widget::{column, container, row, text};
use iced::{Alignment, Length};
use otonari_design::space as gap;

use super::super::icon::Icon;
use super::super::release::{Stage, Step};
use super::super::{App, Message, widget};
use super::{Layout, View};

const DAILY: &str = "Look for updates every day";
const NEWS: &str = "What's new";

const fn renew(step: Step) -> Message {
    Message::Renew(step)
}

impl App {
    /// Above everything else, until somebody takes it away.
    pub(super) fn release_notice(&self) -> Option<View<'_>> {
        let look = self.look;
        self.renewal.notice()?;
        let is_narrow = self.layout() == Layout::Phone;
        let read = Some(renew(Step::Read));
        let news = self.can_update().then(|| {
            if is_narrow {
                widget::icon_button(Icon::External, NEWS, look, look.muted, read)
            } else {
                widget::secondary(None, NEWS, look, read)
            }
        });
        let label = if matches!(self.renewal.stage, Stage::Out(_)) {
            "Skip this version"
        } else {
            "Hide"
        };
        let dismiss = Some(renew(Step::Dismiss));
        let content = row![
            text(self.release_words()).size(14).width(Length::Fill),
            news,
            self.release_action(),
            widget::icon_button(Icon::Remove, label, look, look.muted, dismiss)
        ]
        .spacing(gap::S)
        .align_y(Alignment::Center);
        let notice = container(content)
            .width(Length::Fill)
            .padding([gap::S, gap::L])
            .style(move |_| look.plain(look.surface[1]));
        Some(notice.into())
    }

    /// The same among the settings, where somebody can also ask.
    pub(super) fn release_settings(&self) -> View<'_> {
        let look = self.look;
        let news = self.can_update().then(|| {
            let read = Some(renew(Step::Read));
            widget::secondary(None, NEWS, look, read)
        });
        let state = (self.renewal.stage != Stage::Unknown).then(|| {
            row![
                text(self.release_words()).size(14).width(Length::Fill),
                news,
                self.release_action()
            ]
            .spacing(gap::S)
            .align_y(Alignment::Center)
        });
        let daily = widget::switch(DAILY, self.prefs.daily_look, look, |on| {
            renew(Step::Daily(on))
        });
        let can_look = self.renewal.stage != Stage::Looking && !self.renewal.is_settled();
        let ask = can_look.then(|| renew(Step::Look));
        let looking = row![daily, widget::secondary(None, "Look now", look, ask)]
            .spacing(gap::L)
            .align_y(Alignment::Center)
            .wrap()
            .vertical_spacing(gap::S);
        column![state, looking].spacing(gap::L).into()
    }

    /// Otherwise the main button leads to the page of the release.
    const fn can_update(&self) -> bool {
        matches!(self.renewal.stage, Stage::Out(_)) && self.renewal.can_install
    }

    fn release_words(&self) -> String {
        match &self.renewal.stage {
            Stage::Unknown => String::new(),
            Stage::Looking => "Looking for updates…".to_owned(),
            Stage::Latest => "This is the latest version".to_owned(),
            Stage::NotFound(error) => error.clone(),
            Stage::Out(release) => format!("Otonari {} is out", release.version),
            Stage::Installing(release) => format!("Installing Otonari {}…", release.version),
            Stage::Failed(release, error) => {
                format!("Otonari {} is not installed. {error}", release.version)
            }
            Stage::Installed(release) => {
                format!("Otonari {} is ready. Restart to use it", release.version)
            }
        }
    }

    fn release_action(&self) -> Option<View<'_>> {
        let look = self.look;
        let primary = |label, step| Some(widget::primary(None, label, look, Some(renew(step))));
        match &self.renewal.stage {
            Stage::Unknown
            | Stage::Looking
            | Stage::Latest
            | Stage::NotFound(_)
            | Stage::Installing(_) => None,
            Stage::Out(_) if self.renewal.can_install => primary("Update", Step::Install),
            Stage::Out(_) => primary("Get it", Step::Read),
            Stage::Failed(..) => primary("Try again", Step::Install),
            Stage::Installed(_) => primary("Restart", Step::Restart),
        }
    }
}
