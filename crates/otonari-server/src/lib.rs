//! Otonari for a home server. Whoever knows the password gets the engine and the web app.

mod agent;
mod api;
mod attempts;
pub mod config;
mod events;
mod files;
mod guard;
mod password;
mod sessions;

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;

use anyhow::Context as _;
use axum::extract::DefaultBodyLimit;
use axum::extract::connect_info::IntoMakeServiceWithConnectInfo;
use axum::middleware::from_fn_with_state;
use axum::routing::{Router, get, post};
use otonari_engine::Engine;

use crate::attempts::{Attempts, Checks};
use crate::config::Public;
use crate::files::Files;
use crate::sessions::Sessions;

/// Enough for a list of 500 tracks.
const LONGEST_BODY: usize = 256 * 1024;

#[derive(Debug)]
pub struct Server {
    engine: Engine,
    sessions: Arc<Sessions>,
    attempts: Attempts,
    checks: Checks,
    files: Files,
    public: Public,
    trust_proxy: bool,
}

impl Server {
    /// `web` is the folder with the web app, and `data` the one for its sessions.
    pub fn new(
        engine: Engine,
        password: &str,
        public: Public,
        trust_proxy: bool,
        data: &Path,
        web: &Path,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            sessions: Arc::new(Sessions::open(data.join("sessions.json"), password)?),
            attempts: Attempts::default(),
            checks: Checks::default(),
            files: Files::open(web, &public)
                .with_context(|| format!("there is no web app in {}", web.display()))?,
            engine,
            public,
            trust_proxy,
        })
    }

    async fn check(&self, password: String) -> bool {
        let sessions = self.sessions.clone();
        self.checks
            .run(move || sessions.password().is(&password))
            .await
    }

    pub fn into_service(self) -> IntoMakeServiceWithConnectInfo<Router, SocketAddr> {
        let files = self.files.router();
        let server = Arc::new(self);
        let api = Router::new()
            .route(guard::HEALTH, get(async || "ok"))
            .route("/api/login", post(api::log_in))
            .route("/api/logout", post(api::log_out))
            .route("/api/session", get(api::look))
            .route("/api/events", get(events::events))
            .route("/api/command", post(api::command))
            .route("/api/ask", post(api::ask))
            .route("/api/save", post(api::save))
            .route("/api/searches", post(api::keep_search))
            .route("/api/change-playlist", post(api::change_playlist))
            .route("/api/edit-playlists", post(api::edit_playlists))
            .route("/api/queue", get(api::queue))
            .route("/api/art", get(api::art))
            .route("/api/setup", get(api::setup).post(api::change))
            .route("/api/agent-key", post(api::agent_key))
            .route("/api/sonos-accounts", post(api::sonos_accounts))
            .route("/api/spotify-login", post(api::begin_spotify_login))
            .route("/auth/spotify/callback", get(api::finish_spotify_login))
            .route("/auth/page.css", get(api::page_style))
            .layer(DefaultBodyLimit::max(LONGEST_BODY));
        api.merge(agent::router(&server))
            .fallback_service(files.with_state(()))
            .layer(from_fn_with_state(server.clone(), guard::guard))
            .with_state(server)
            .into_make_service_with_connect_info()
    }
}
