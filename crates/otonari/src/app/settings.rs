//! Changing who listens, with which account and where. The first start asks for the same things.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::Path;

use iced::{Task, task};
use otonari_core::api::SonosAccount;
use otonari_core::{OutputId, ProfileId, Volume};
use otonari_engine::Settings;
use otonari_spotify::ClientId;

use super::prefs::Appearance;
use super::{App, Message, Page};
use crate::desktop::login;

pub const DASHBOARD: &str = "https://developer.spotify.com/dashboard";
/// Where a new volume limit starts.
const FIRST_LIMIT: u8 = 40;

#[derive(Debug, Clone)]
pub enum Setting {
    EditClientId,
    ClientId(String),
    SaveClientId,
    Copy(Cow<'static, str>),
    OpenPage(&'static str),
    PersonName(String),
    AddPerson,
    LogIn(ProfileId),
    StopLogin,
    LoggedIn(Result<ProfileId, String>),
    LogOut(ProfileId),
    AskRemove(Option<ProfileId>),
    Remove(ProfileId),
    Limit(ProfileId, bool),
    LimitMoved(ProfileId, f32),
    LimitReleased,
    /// A limit or an owner is in place, and what was too loud is turned down.
    Limited(Result<(), String>),
    Owner(OutputId, Option<ProfileId>),
    FindAccounts,
    Accounts(Result<Vec<SonosAccount>, String>),
    Link(ProfileId, u32),
    Linked(ProfileId, u32, Result<(), String>),
    /// Whether this computer plays.
    PlayHere(bool),
    PlaysHere(Result<(), String>),
    /// Whether AI agents get in.
    Agent(bool),
    Appearance(Appearance),
    /// Whether the bars of a room that plays move.
    MovingBars(bool),
    /// Leaves the first-start screen.
    Finish,
}

/// What is half entered or on its way.
#[derive(Debug, Default)]
pub struct Setup {
    /// Whether the first-start screen is shown.
    pub open: bool,
    pub client_id: Option<String>,
    /// The client ID being typed.
    pub draft: Option<String>,
    pub name: String,
    /// Who logs in in the browser right now.
    pub login: Option<(ProfileId, task::Handle)>,
    /// Who is about to be removed.
    pub removing: Option<ProfileId>,
    pub limit: Option<(ProfileId, f32)>,
    pub accounts: Option<Vec<SonosAccount>>,
    pub searching: bool,
    /// Whose Sonos account is whose, by serial.
    pub linked: BTreeMap<u32, ProfileId>,
    /// Connects Claude Code with this Otonari.
    pub agent_command: String,
}

impl Setup {
    pub fn new(settings: &Settings) -> Self {
        let linked = settings.people.iter().filter_map(|person| {
            let account = person.sonos.as_ref()?;
            Some((account.serial, person.id.clone()))
        });
        Self {
            open: settings.client_id.is_none(),
            client_id: settings.client_id.clone().map(String::from),
            linked: linked.collect(),
            ..Self::default()
        }
    }
}

impl App {
    pub(super) fn set(&mut self, setting: Setting) -> Task<Message> {
        let changed = match setting {
            Setting::EditClientId => {
                self.setup.draft = Some(self.setup.client_id.clone().unwrap_or_default());
                Ok(())
            }
            Setting::ClientId(text) => {
                self.setup.draft = Some(text);
                Ok(())
            }
            Setting::SaveClientId => self.save_client_id(),
            Setting::Copy(text) => {
                self.say("Copied");
                return iced::clipboard::write(text.into_owned());
            }
            Setting::OpenPage(page) => login::open(page),
            Setting::PersonName(name) => {
                self.setup.name = name;
                Ok(())
            }
            Setting::AddPerson => self.add_person(),
            Setting::LogIn(id) => return self.log_in(id),
            Setting::StopLogin => {
                self.stop_login();
                Ok(())
            }
            Setting::LoggedIn(answer) => {
                self.setup.login = None;
                answer.map(|id| self.say(format!("{} is logged in", self.name(&id))))
            }
            Setting::LogOut(id) => self.link.set(|engine| engine.log_out(&id)),
            Setting::AskRemove(id) => {
                self.setup.removing = id;
                Ok(())
            }
            Setting::Remove(id) => {
                self.setup.removing = None;
                self.setup.linked.retain(|_, owner| *owner != id);
                self.link.set(|engine| engine.remove_person(&id))
            }
            Setting::Limit(id, limited) => {
                let cap = limited.then_some(Volume::new(FIRST_LIMIT));
                return self.limit_to(id, cap);
            }
            Setting::LimitMoved(id, value) => {
                self.setup.limit = Some((id, value));
                Ok(())
            }
            Setting::LimitReleased => match self.setup.limit.take() {
                Some((id, value)) => return self.limit_to(id, Some(Self::percent(value))),
                None => Ok(()),
            },
            Setting::Limited(done) | Setting::PlaysHere(done) => done,
            Setting::Owner(room, owner) => {
                let owned = self.link.clone().own(room, owner);
                return Task::perform(owned, |done| Message::Set(Setting::Limited(done)));
            }
            Setting::FindAccounts => {
                if self.setup.searching {
                    return Task::none();
                }
                self.setup.searching = true;
                return Task::perform(self.link.clone().sonos_accounts(), |accounts| {
                    Message::Set(Setting::Accounts(accounts))
                });
            }
            Setting::Accounts(accounts) => {
                self.setup.searching = false;
                accounts.map(|accounts| self.setup.accounts = Some(accounts))
            }
            Setting::Link(id, serial) => {
                let linking = self.link.clone().link_sonos(id.clone(), serial);
                return Task::perform(linking, move |done| {
                    Message::Set(Setting::Linked(id.clone(), serial, done))
                });
            }
            Setting::Linked(id, serial, done) => done.map(|()| {
                self.setup.linked.retain(|_, owner| *owner != id);
                self.setup.linked.insert(serial, id);
            }),
            Setting::PlayHere(on) => {
                let turned = self.link.clone().play_here(on);
                return Task::perform(turned, |done| Message::Set(Setting::PlaysHere(done)));
            }
            Setting::Agent(on) => self.turn_agents(on),
            Setting::Appearance(appearance) => {
                self.wear(appearance);
                Ok(())
            }
            Setting::MovingBars(on) => {
                self.prefs.still_bars = !on;
                self.remember();
                Ok(())
            }
            Setting::Finish => return self.finish(),
        };
        if let Err(error) = changed {
            self.say(error);
        }
        Task::none()
    }

    fn finish(&mut self) -> Task<Message> {
        self.setup.open = false;
        self.prefs.welcomed = true;
        self.remember();
        self.go(Page::Home)
    }

    fn wear(&mut self, appearance: Appearance) {
        self.prefs.appearance = appearance;
        self.dress();
        self.remember();
    }

    fn turn_agents(&mut self, on: bool) -> Result<(), String> {
        self.let_agents_in(on)?;
        self.prefs.agent = on;
        self.remember();
        Ok(())
    }

    pub(super) fn let_agents_in(&mut self, on: bool) -> Result<(), String> {
        self.door = None;
        if on {
            let folder = self.folder.as_deref().unwrap_or(Path::new("."));
            self.door = Some(self.link.let_agents_in(folder)?);
        }
        Ok(())
    }

    fn limit_to(&self, id: ProfileId, cap: Option<Volume>) -> Task<Message> {
        let limited = self.link.clone().limit(id, cap);
        Task::perform(limited, |done| Message::Set(Setting::Limited(done)))
    }

    fn save_client_id(&mut self) -> Result<(), String> {
        let draft = self.setup.draft.clone().unwrap_or_default();
        let client: ClientId = draft
            .parse()
            .map_err(|_| "A client ID has 32 characters: digits and a to f".to_owned())?;
        let text = String::from(client.clone());
        self.link.set(|engine| engine.set_client_id(client))?;
        self.setup.client_id = Some(text);
        self.setup.draft = None;
        Ok(())
    }

    fn add_person(&mut self) -> Result<(), String> {
        let name = self.setup.name.trim().to_owned();
        if name.is_empty() {
            return Ok(());
        }
        self.link.set(|engine| engine.add_person(&name))?;
        self.setup.name.clear();
        Ok(())
    }

    fn log_in(&mut self, id: ProfileId) -> Task<Message> {
        self.stop_login();
        let page = self
            .link
            .set(|engine| engine.begin_login(&id, login::REDIRECT));
        match page {
            Ok(page) => {
                let login = login::log_in(self.link.clone(), page);
                let done = |answer| Message::Set(Setting::LoggedIn(answer));
                let (task, handle) = Task::perform(login, done).abortable();
                self.setup.login = Some((id, handle));
                task
            }
            Err(error) => {
                self.say(error);
                Task::none()
            }
        }
    }

    fn stop_login(&mut self) {
        if let Some((_, waiting)) = self.setup.login.take() {
            waiting.abort();
        }
    }

    pub(super) fn name(&self, id: &ProfileId) -> String {
        let profile = self.state.profiles().get(id);
        profile.map_or_else(|| id.to_string(), |profile| profile.name.clone())
    }
}
