//! Who is logged in to Spotify. Every change happens under one lock, together with the file, so a
//! login that was given up cannot come back.

use std::collections::BTreeMap;
use std::sync::Arc;

use otonari_core::{Answer, ProfileId, Query};
use otonari_spotify::{ClientId, Login, Spotify, SpotifyError, Tokens};
use tokio::task::{AbortHandle, spawn_blocking};
use url::Url;

use crate::EngineError;
use crate::engine::{Shared, lock};
use crate::settings::Person;

const MAX_WAITING: usize = 8;

#[derive(Debug, Default)]
pub struct Logins {
    active: BTreeMap<ProfileId, LoggedIn>,
    /// Logins that wait for the browser, oldest first.
    waiting: Vec<Waiting>,
}

/// Saves the login whenever Spotify replaces it, until dropped.
#[derive(Debug)]
struct LoggedIn {
    spotify: Spotify,
    saving: AbortHandle,
}

impl Drop for LoggedIn {
    fn drop(&mut self) {
        self.saving.abort();
    }
}

/// Stays in the list until the login is complete, so that it can be called off meanwhile.
#[derive(Debug)]
struct Waiting {
    profile: ProfileId,
    state: String,
    login: Option<Login>,
}

impl Logins {
    pub fn get(&self, profile: &ProfileId) -> Option<Spotify> {
        self.active.get(profile).map(|login| login.spotify.clone())
    }

    pub fn all(&self) -> Vec<(ProfileId, Spotify)> {
        let active = self.active.iter();
        active
            .map(|(id, login)| (id.clone(), login.spotify.clone()))
            .collect()
    }

    /// When each login ends, in Unix seconds.
    pub fn until(&self) -> BTreeMap<ProfileId, u64> {
        let until = |login: &LoggedIn| login.spotify.tokens().borrow().login_until();
        let active = self.active.iter();
        active
            .map(|(id, login)| (id.clone(), until(login)))
            .collect()
    }

    fn is_active(&self, profile: &ProfileId, spotify: &Spotify) -> bool {
        let active = self.active.get(profile);
        active.is_some_and(|login| login.spotify.same_login(spotify))
    }
}

impl Shared {
    /// Uses the stored logins. One that cannot be read is reported and left alone.
    pub fn log_everybody_in(self: &Arc<Self>) {
        let (client, people) = {
            let settings = self.settings();
            (settings.client_id.clone(), settings.people.clone())
        };
        let Some(client) = client else { return };
        let mut logins = lock(&self.logins);
        for Person { id, .. } in people {
            match self.store.login(&id) {
                Ok(Some(tokens)) => {
                    let spotify = self.open(client.clone(), tokens);
                    logins.active.insert(id.clone(), self.keep(id, spotify));
                }
                Ok(None) => {}
                Err(error) => {
                    tracing::error!(error = &error as &dyn std::error::Error, profile = %id, "cannot read a login");
                }
            }
        }
    }

    pub fn begin_login(&self, profile: &ProfileId, redirect: &str) -> Result<Url, EngineError> {
        let settings = self.settings();
        if settings.person(profile).is_none() {
            return Err(EngineError::UnknownProfile(profile.clone()));
        }
        let client = settings.client_id.clone().ok_or(EngineError::NoClientId)?;
        let login = Login::new(client, redirect);
        let url = login.url(&self.endpoints)?;
        let mut logins = lock(&self.logins);
        if logins.waiting.len() >= MAX_WAITING {
            logins.waiting.remove(0);
        }
        logins.waiting.push(Waiting {
            profile: profile.clone(),
            state: login.state().to_owned(),
            login: Some(login),
        });
        Ok(url)
    }

    pub async fn finish_login(self: &Arc<Self>, query: &str) -> Result<ProfileId, EngineError> {
        let state = url::form_urlencoded::parse(query.as_bytes())
            .find(|(key, _)| key == "state")
            .map(|(_, value)| value.into_owned())
            .ok_or(SpotifyError::WrongLogin)?;
        let login = lock(&self.logins)
            .waiting
            .iter_mut()
            .find(|waiting| waiting.state == state)
            .and_then(|waiting| waiting.login.take())
            .ok_or(SpotifyError::WrongLogin)?;
        let result = self.exchange(login, query).await;
        let result = result.and_then(|(spotify, account)| self.log_in(&state, spotify, account));
        lock(&self.logins)
            .waiting
            .retain(|waiting| waiting.state != state);
        self.publish_profiles();
        // This computer may play from the account that has just become known.
        if let Err(error) = self.apply_limit_here().await {
            let error = &error as &dyn std::error::Error;
            tracing::warn!(error, "cannot turn down this computer");
        }
        result
    }

    /// The session behind an answer from Spotify, and the ID of its account.
    async fn exchange(&self, login: Login, query: &str) -> Result<(Spotify, String), EngineError> {
        let client = self.settings().client_id.clone();
        let client = client.ok_or(EngineError::NoClientId)?;
        let tokens = login.finish(&self.http, &self.endpoints, query).await?;
        let spotify = self.open(client, tokens);
        let account = spotify.account().await?.id;
        Ok((spotify, account))
    }

    /// Completes the login that waits as `state`, unless it was called off meanwhile.
    fn log_in(
        self: &Arc<Self>,
        state: &str,
        spotify: Spotify,
        account: String,
    ) -> Result<ProfileId, EngineError> {
        let mut settings = self.settings();
        let mut logins = lock(&self.logins);
        let mut waiting = logins.waiting.iter();
        let waiting = waiting.find(|waiting| waiting.state == state);
        let id = waiting.ok_or(SpotifyError::WrongLogin)?.profile.clone();
        let mut new = settings.clone();
        let mut others = new.people.iter().filter(|person| person.id != id);
        if let Some(other) = others.find(|person| person.spotify_id.as_ref() == Some(&account)) {
            return Err(EngineError::SameAccount(other.name.clone()));
        }
        new.person_mut(&id)?.spotify_id = Some(account);
        // First, so that another account never starts with them.
        self.cache.forget(&id);
        self.store.save_login(&id, &spotify.tokens().borrow())?;
        self.store.save_settings(&new)?;
        *settings = new;
        let login = self.keep(id.clone(), spotify);
        logins.active.insert(id.clone(), login);
        self.look.notify_one();
        Ok(id)
    }

    /// Forgets the login of `profile`, and any that was started for them.
    pub fn log_out(&self, profile: &ProfileId) -> Result<(), EngineError> {
        let mut logins = lock(&self.logins);
        logins.waiting.retain(|waiting| waiting.profile != *profile);
        logins.active.remove(profile);
        self.cache.forget(profile);
        self.store.delete_login(profile)?;
        drop(logins);
        self.cancel_sleep_timers_of(profile);
        self.look.notify_one();
        Ok(())
    }

    /// Passes `error` on. When it means that this login of `profile` is over, everybody learns that
    /// too. A newer login stays.
    pub fn failed(
        &self,
        profile: &ProfileId,
        spotify: &Spotify,
        error: SpotifyError,
    ) -> EngineError {
        if matches!(error, SpotifyError::LoginExpired) {
            let mut logins = lock(&self.logins);
            if logins.is_active(profile, spotify) {
                tracing::warn!(%profile, "a Spotify login has ended");
                logins.active.remove(profile);
                self.cache.forget(profile);
                if let Err(error) = self.store.delete_login(profile) {
                    tracing::error!(error = &error as &dyn std::error::Error, %profile, "cannot delete a login");
                }
            }
            drop(logins);
            self.publish_profiles();
        }
        error.into()
    }

    /// Keeps `answer` for later, unless this login of `profile` is over.
    pub async fn keep_list(
        self: &Arc<Self>,
        profile: &ProfileId,
        spotify: &Spotify,
        query: &Query,
        answer: &Answer,
    ) {
        let shared = self.clone();
        let (profile, spotify) = (profile.clone(), spotify.clone());
        let (query, answer) = (query.clone(), answer.clone());
        let kept = spawn_blocking(move || {
            let logins = lock(&shared.logins);
            if logins.is_active(&profile, &spotify) {
                shared.cache.keep_list(&profile, &query, &answer);
            }
        });
        let _ = kept.await;
    }

    fn open(&self, client: ClientId, tokens: Tokens) -> Spotify {
        Spotify::new(
            self.http.clone(),
            self.endpoints.clone(),
            client,
            tokens,
            self.quota.clone(),
        )
    }

    fn keep(self: &Arc<Self>, id: ProfileId, spotify: Spotify) -> LoggedIn {
        let (shared, mine) = (Arc::downgrade(self), spotify.clone());
        let mut tokens = spotify.tokens();
        let saving = tokio::spawn(async move {
            while tokens.changed().await.is_ok() {
                let Some(shared) = shared.upgrade() else {
                    return;
                };
                let logins = lock(&shared.logins);
                if !logins.is_active(&id, &mine) {
                    return;
                }
                if let Err(error) = shared.store.save_login(&id, &tokens.borrow_and_update()) {
                    tracing::error!(error = &error as &dyn std::error::Error, profile = %id, "cannot save a login");
                }
            }
        });
        LoggedIn {
            spotify,
            saving: saving.abort_handle(),
        }
    }
}
