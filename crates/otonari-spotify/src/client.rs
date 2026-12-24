//! Sends requests for one account, and keeps its login fresh.

use std::sync::{Arc, Mutex as StdMutex, MutexGuard, PoisonError};
use std::time::Duration;

use otonari_core::MediaUri;
use reqwest::header::CONTENT_LENGTH;
use reqwest::{Method, Response, StatusCode};
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::{Mutex, OnceCell, watch};
use tokio::time::{Instant, sleep};

use crate::error::check;
use crate::player::{DEVICES, PLAYBACK};
use crate::quota::{Quota, kind};
use crate::station::Stations;
use crate::wire::Shared;
use crate::{ClientId, Endpoints, SpotifyError, Tokens};

const TIMEOUT: Duration = Duration::from_secs(15);
/// Before each further attempt while Spotify is down.
const PAUSES: [Duration; 2] = [Duration::from_millis(300), Duration::from_secs(1)];
/// Longer waits are reported instead: nobody looks at a spinner for a minute.
const LONGEST_WAIT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone)]
pub struct Spotify(Arc<Session>);

#[derive(Debug)]
struct Session {
    http: reqwest::Client,
    endpoints: Endpoints,
    client: ClientId,
    tokens: watch::Sender<Tokens>,
    refreshing: Mutex<()>,
    /// Spotify asked to wait, so it is left alone until then.
    blocked: StdMutex<Option<Instant>>,
    quota: Quota,
    /// The ID of the account, once it was needed.
    account: OnceCell<String>,
    stations: Stations,
}

pub(crate) struct Call {
    method: Method,
    path: String,
    query: Vec<(&'static str, String)>,
    body: Option<Value>,
}

impl Call {
    pub(crate) fn new(method: Method, path: impl Into<String>) -> Self {
        Self {
            method,
            path: path.into(),
            query: Vec::new(),
            body: None,
        }
    }

    pub(crate) fn get(path: impl Into<String>) -> Self {
        Self::new(Method::GET, path)
    }

    #[allow(clippy::needless_pass_by_value)]
    pub(crate) fn query(mut self, name: &'static str, value: impl ToString) -> Self {
        self.query.push((name, value.to_string()));
        self
    }

    pub(crate) fn body(mut self, body: Value) -> Self {
        self.body = Some(body);
        self
    }
}

impl Spotify {
    /// `quota` belongs to all accounts of the same `client`.
    pub fn new(
        http: reqwest::Client,
        endpoints: Endpoints,
        client: ClientId,
        tokens: Tokens,
        quota: Quota,
    ) -> Self {
        Self(Arc::new(Session {
            http,
            endpoints,
            client,
            tokens: watch::Sender::new(tokens),
            refreshing: Mutex::new(()),
            blocked: StdMutex::new(None),
            quota,
            account: OnceCell::new(),
            stations: Stations::default(),
        }))
    }

    pub(crate) async fn account_id(&self) -> Result<&str, SpotifyError> {
        let ask = async || Ok(self.account().await?.id);
        self.0
            .account
            .get_or_try_init(ask)
            .await
            .map(String::as_str)
    }

    pub(crate) fn stations(&self) -> &Stations {
        &self.0.stations
    }

    /// Whether Spotify refuses for now to tell what plays.
    pub fn hides_playback(&self) -> bool {
        self.refuses(PLAYBACK)
    }

    /// Whether Spotify refuses for now to tell how loud every device is.
    pub fn hides_volumes(&self) -> bool {
        self.refuses(PLAYBACK) || self.refuses(DEVICES)
    }

    fn refuses(&self, path: &str) -> bool {
        self.0.quota.left(&kind(&Method::GET, path)).is_some()
    }

    /// Whether both came from the same login.
    pub fn same_login(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// The login, which must be stored again whenever it changes: Spotify may replace the refresh
    /// token, and the old one then stops working.
    pub fn tokens(&self) -> watch::Receiver<Tokens> {
        self.0.tokens.subscribe()
    }

    pub(crate) async fn fetch<T: DeserializeOwned>(&self, call: Call) -> Result<T, SpotifyError> {
        Ok(self.send(call).await?.json().await?)
    }

    /// What `media` is called where its link leads. That needs no login, and also works for what
    /// Spotify hides from apps.
    pub(crate) async fn shared(&self, media: &MediaUri) -> Result<Shared, SpotifyError> {
        let session = &self.0;
        let request = session
            .http
            .get(format!("{}/oembed", session.endpoints.open))
            .query(&[("url", media.link())])
            .timeout(TIMEOUT);
        Ok(check(request.send().await?).await?.json().await?)
    }

    pub(crate) async fn send(&self, call: Call) -> Result<Response, SpotifyError> {
        let session = &self.0;
        let mut access = self.access(None).await?;
        let mut renewed = false;
        let mut pauses = PAUSES.into_iter();
        let kind = kind(&call.method, &call.path);
        loop {
            session.wait_if_blocked().await?;
            if let Some(left) = session.quota.left(&kind) {
                return Err(SpotifyError::QuotaExceeded(left));
            }
            let response = session.request(&call, &access).await?;
            if response.status() == StatusCode::UNAUTHORIZED && !renewed {
                renewed = true;
                access = self.access(Some(access)).await?;
                continue;
            }
            let error = match check(response).await {
                Ok(response) => return Ok(response),
                Err(error) => error,
            };
            match &error {
                SpotifyError::RateLimited(wait) => session.block(*wait),
                SpotifyError::QuotaExceeded(wait) => session.quota.use_up(&kind, *wait),
                _ => {}
            }
            let Some(pause) = pauses.next() else {
                return Err(error);
            };
            match error {
                // The block knows how long to wait.
                SpotifyError::RateLimited(_) => {}
                // A change may have been made despite the error.
                SpotifyError::Down(_) if call.method == Method::GET => sleep(pause).await,
                _ => return Err(error),
            }
        }
    }

    /// An access token other than `rejected`. Requests that need a new one at the same time share it.
    ///
    /// Refreshing goes on when the request that needed it is given up: Spotify may already have
    /// replaced the refresh token, and without the answer the login would be lost.
    async fn access(&self, rejected: Option<String>) -> Result<String, SpotifyError> {
        if let Some(access) = self.0.usable(rejected.as_deref()) {
            return Ok(access);
        }
        let session = self.0.clone();
        tokio::spawn(async move { session.refresh(rejected.as_deref()).await })
            .await
            .map_err(|error| SpotifyError::Unexpected(error.to_string()))?
    }
}

impl Session {
    async fn request(&self, call: &Call, access: &str) -> Result<Response, SpotifyError> {
        let request = self
            .http
            .request(
                call.method.clone(),
                format!("{}{}", self.endpoints.api, call.path),
            )
            .timeout(TIMEOUT)
            .bearer_auth(access)
            .query(&call.query);
        let request = match &call.body {
            Some(body) => request.json(body),
            None if call.method == Method::GET => request,
            // Servers may refuse a change that does not say it is empty.
            None => request.header(CONTENT_LENGTH, 0),
        };
        Ok(request.send().await?)
    }

    fn usable(&self, rejected: Option<&str>) -> Option<String> {
        let tokens = self.tokens.borrow();
        let usable = !tokens.is_stale() && rejected != Some(tokens.access.as_str());
        usable.then(|| tokens.access.clone())
    }

    async fn refresh(&self, rejected: Option<&str>) -> Result<String, SpotifyError> {
        let _refreshing = self.refreshing.lock().await;
        if let Some(access) = self.usable(rejected) {
            return Ok(access);
        }
        let old = self.tokens.borrow().clone();
        let new = old
            .refreshed(&self.http, &self.endpoints, &self.client)
            .await?;
        let access = new.access.clone();
        self.tokens.send_replace(new);
        Ok(access)
    }

    /// Remembers how long Spotify wants to be left alone. A shorter wait does not end a longer one.
    fn block(&self, wait: Duration) {
        let until = Instant::now().checked_add(wait);
        let mut blocked = self.blocked();
        *blocked = (*blocked).max(until);
    }

    /// Waits out a short pause and fails for a long one.
    async fn wait_if_blocked(&self) -> Result<(), SpotifyError> {
        loop {
            let until = *self.blocked();
            let left = until.map_or(Duration::ZERO, |until| {
                until.saturating_duration_since(Instant::now())
            });
            if left.is_zero() {
                return Ok(());
            }
            if left > LONGEST_WAIT {
                return Err(SpotifyError::RateLimited(left));
            }
            sleep(left).await;
        }
    }

    fn blocked(&self) -> MutexGuard<'_, Option<Instant>> {
        self.blocked.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
