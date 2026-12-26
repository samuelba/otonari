//! Looking for a newer Otonari, and changing over to it.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use iced::Task;
use otonari_core::api::sentence;
use otonari_update::{Origin, Release, UpdateError, Version};

use super::{App, Message};
use crate::desktop::{login, program};

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// How often to see whether a day is over. A timer for the whole day stops while the computer
/// sleeps.
pub const HOUR: Duration = Duration::from_secs(60 * 60);

#[derive(Debug, Clone)]
pub enum Step {
    /// Looks when the last time was a day ago.
    Due,
    /// Somebody asks.
    Look,
    Looked {
        is_asked: bool,
        found: Result<Option<Found>, String>,
    },
    Install,
    /// With the version that is in place now.
    Installed(Result<Version, String>),
    Restart,
    /// Opens the page of the release.
    Read,
    /// Takes the notice away. This release does not show it again.
    Dismiss,
    /// Whether to look every day.
    Daily(bool),
}

#[derive(Debug, Clone)]
pub struct Found {
    pub release: Release,
    /// Somebody ran the installer while Otonari was open.
    pub is_in_place: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Unknown,
    Looking,
    Latest,
    NotFound(String),
    Out(Release),
    Installing(Release),
    Failed(Release, String),
    Installed(Release),
}

impl Stage {
    pub const fn release(&self) -> Option<&Release> {
        match self {
            Self::Unknown | Self::Looking | Self::Latest | Self::NotFound(_) => None,
            Self::Out(release)
            | Self::Installing(release)
            | Self::Failed(release, _)
            | Self::Installed(release) => Some(release),
        }
    }
}

#[derive(Debug, Default)]
pub struct Renewal {
    pub stage: Stage,
    pub is_dismissed: bool,
    /// Whether this Otonari can replace itself. A package cannot.
    pub can_install: bool,
    looked: Option<SystemTime>,
    /// Tells `main` to start Otonari again.
    restart: Arc<AtomicBool>,
}

impl Renewal {
    pub fn new(can_change: bool, restart: Arc<AtomicBool>) -> Self {
        let origin = program::path().map(|path| Origin::of(&path));
        Self {
            can_install: can_change && matches!(origin, Ok(Origin::Script { .. })),
            restart,
            ..Self::default()
        }
    }

    /// What the notice is about.
    pub fn notice(&self) -> Option<&Release> {
        self.stage.release().filter(|_| !self.is_dismissed)
    }

    fn is_due(&self, now: SystemTime) -> bool {
        let Some(looked) = self.looked else {
            return true;
        };
        // After the clock was set back nobody knows.
        now.duration_since(looked).map_or(true, |past| past >= DAY)
    }

    /// An update is on its way or in place, and nothing else matters until the restart.
    pub const fn is_settled(&self) -> bool {
        matches!(self.stage, Stage::Installing(_) | Stage::Installed(_))
    }
}

/// What the installer put in place last, maybe while Otonari was open.
fn in_place() -> Option<Version> {
    match Origin::of(&program::path().ok()?) {
        Origin::Script { installed } => installed,
        Origin::Other => None,
    }
}

async fn look() -> Result<Option<Found>, UpdateError> {
    let release = otonari_update::newer().await?;
    Ok(release.map(|release| Found {
        is_in_place: in_place().is_some_and(|installed| installed >= release.version),
        release,
    }))
}

/// Never replaces something newer: the notice may be old.
async fn install(version: Version, installed: Option<Version>) -> Result<Version, UpdateError> {
    if let Some(installed) = installed.filter(|installed| *installed >= version) {
        return Ok(installed);
    }
    otonari_update::install(&version).await?;
    Ok(version)
}

impl App {
    pub(super) fn renew(&mut self, step: Step) -> Task<Message> {
        match step {
            Step::Due => {
                let is_wanted = self.prefs.daily_look && !self.renewal.is_settled();
                if is_wanted && self.renewal.is_due(SystemTime::now()) {
                    return look_for(false);
                }
            }
            Step::Look => {
                if !self.renewal.is_settled() {
                    self.renewal.stage = Stage::Looking;
                    return look_for(true);
                }
            }
            Step::Looked { is_asked, found } => self.looked(is_asked, found),
            Step::Install => return self.install(),
            Step::Installed(done) => {
                let stage = std::mem::take(&mut self.renewal.stage);
                self.renewal.stage = match (stage, done) {
                    (Stage::Installing(release), Ok(version)) => {
                        Stage::Installed(Release { version, ..release })
                    }
                    (Stage::Installing(release), Err(error)) => Stage::Failed(release, error),
                    (stage, _) => stage,
                };
                self.renewal.is_dismissed = false;
            }
            Step::Restart => {
                self.renewal.restart.store(true, Ordering::Relaxed);
                return Task::done(Message::Close);
            }
            Step::Read => {
                let release = self.renewal.stage.release();
                let opened = release.map(|release| login::open(&release.page));
                if let Some(Err(error)) = opened {
                    self.say(error);
                }
            }
            Step::Dismiss => {
                self.renewal.is_dismissed = true;
                if let Stage::Out(release) = &self.renewal.stage {
                    self.prefs.skipped = Some(release.version.to_string());
                    self.remember();
                }
            }
            Step::Daily(on) => {
                self.prefs.daily_look = on;
                self.remember();
                return Task::done(Message::Renew(Step::Due));
            }
        }
        Task::none()
    }

    fn looked(&mut self, is_asked: bool, found: Result<Option<Found>, String>) {
        // Without an answer the next hour tries again.
        if found.is_ok() {
            self.renewal.looked = Some(SystemTime::now());
        }
        if self.renewal.is_settled() {
            return;
        }
        self.renewal.stage = match found {
            Ok(Some(found)) => {
                let version = found.release.version.to_string();
                self.renewal.is_dismissed =
                    !found.is_in_place && self.prefs.skipped.as_ref() == Some(&version);
                if found.is_in_place {
                    Stage::Installed(found.release)
                } else {
                    Stage::Out(found.release)
                }
            }
            Ok(None) => Stage::Latest,
            Err(error) if is_asked => Stage::NotFound(error),
            Err(error) => {
                tracing::info!(%error, "cannot look for a newer release");
                return;
            }
        };
    }

    fn install(&mut self) -> Task<Message> {
        let (Stage::Out(release) | Stage::Failed(release, _)) = &self.renewal.stage else {
            return Task::none();
        };
        if !self.renewal.can_install {
            return Task::none();
        }
        let release = release.clone();
        let version = release.version.clone();
        self.renewal.stage = Stage::Installing(release);
        self.renewal.is_dismissed = false;
        Task::perform(install(version, in_place()), |done| {
            Message::Renew(Step::Installed(done.map_err(sentence)))
        })
    }
}

fn look_for(is_asked: bool) -> Task<Message> {
    Task::perform(look(), move |found| {
        let found = found.map_err(sentence);
        Message::Renew(Step::Looked { is_asked, found })
    })
}

#[cfg(test)]
mod tests;
