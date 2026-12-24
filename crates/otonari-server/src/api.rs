//! What the web app can ask for and change.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Instant;

use axum::extract::{ConnectInfo, Extension, Json, Query, RawQuery, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, RETRY_AFTER, SET_COOKIE};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use otonari_core::api::{
    AgentKey, Ask, BeginLogin, Change, ChangePlaylist, EditPlaylists, Edited, Login, LoginPage,
    PlaylistVersion, Problem, Save, Session, Setup, SonosAccount, sentence,
};
use otonari_core::{Answer, Command, OutputId, Queue};
use otonari_engine::EngineError;
use serde::Deserialize;

use crate::guard::Token;
use crate::{Server, agent};

const LONGEST_NAME: usize = 40;

/// What went wrong, as a sentence.
#[derive(Debug)]
pub struct ApiError(pub StatusCode, pub String);

type Result<T> = std::result::Result<T, ApiError>;

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(Problem { error: self.1 })).into_response()
    }
}

impl From<EngineError> for ApiError {
    fn from(error: EngineError) -> Self {
        let status = match &error {
            EngineError::UnknownOutput(_)
            | EngineError::UnknownProfile(_)
            | EngineError::NoPicture => StatusCode::NOT_FOUND,
            EngineError::Sonos(_) | EngineError::Spotify(_) => StatusCode::BAD_GATEWAY,
            EngineError::Store(_) => StatusCode::INTERNAL_SERVER_ERROR,
            _ => StatusCode::UNPROCESSABLE_ENTITY,
        };
        Self(status, sentence(error))
    }
}

impl From<std::io::Error> for ApiError {
    fn from(error: std::io::Error) -> Self {
        EngineError::from(error).into()
    }
}

fn refused(error: impl std::fmt::Display) -> ApiError {
    ApiError(StatusCode::UNPROCESSABLE_ENTITY, sentence(error))
}

pub async fn log_in(
    State(server): State<Arc<Server>>,
    connection: ConnectInfo<SocketAddr>,
    old: Option<Extension<Token>>,
    headers: HeaderMap,
    Json(login): Json<Login>,
) -> Result<Response> {
    let client = server.client(&connection, &headers);
    if let Err(wait) = server.attempts.begin(client, Instant::now()) {
        tracing::warn!(%client, "too many wrong passwords");
        let minutes = wait.as_secs().div_ceil(60);
        let error = format!("Too many wrong passwords. Try again in {minutes} min.");
        let error = ApiError(StatusCode::TOO_MANY_REQUESTS, error);
        let seconds = wait.as_secs().max(1).to_string();
        return Ok(([(RETRY_AFTER, seconds)], error).into_response());
    }
    let is_right = server.check(login.password).await;
    if !is_right {
        tracing::warn!(%client, "wrong password");
        let error = "That is not the password".to_owned();
        return Err(ApiError(StatusCode::UNAUTHORIZED, error));
    }
    server.attempts.forgive(client);
    if let Some(Extension(Token(old))) = old {
        server.sessions.end(&old)?;
    }
    let token = server.sessions.begin()?;
    let cookie = [(SET_COOKIE, server.set_cookie(Some(&token)))];
    Ok((cookie, Json(session())).into_response())
}

fn session() -> Session {
    Session {
        version: env!("CARGO_PKG_VERSION").to_owned(),
    }
}

pub async fn look(
    State(server): State<Arc<Server>>,
    Extension(Token(token)): Extension<Token>,
) -> Result<Response> {
    let answer = Json(session()).into_response();
    if server.sessions.renew(&token)? {
        let cookie = [(SET_COOKIE, server.set_cookie(Some(&token)))];
        return Ok((cookie, answer).into_response());
    }
    Ok(answer)
}

pub async fn log_out(
    State(server): State<Arc<Server>>,
    Extension(Token(token)): Extension<Token>,
) -> Result<Response> {
    server.sessions.end(&token)?;
    let cookie = [(SET_COOKIE, server.set_cookie(None))];
    Ok((cookie, StatusCode::NO_CONTENT).into_response())
}

pub async fn command(
    State(server): State<Arc<Server>>,
    Json(command): Json<Command>,
) -> Result<StatusCode> {
    server.engine.execute(&command).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn ask(
    State(server): State<Arc<Server>>,
    Json(Ask { profile, query }): Json<Ask>,
) -> Result<Json<Answer>> {
    Ok(Json(server.engine.ask(&profile, &query).await?))
}

pub async fn save(State(server): State<Arc<Server>>, Json(save): Json<Save>) -> Result<StatusCode> {
    let Save {
        profile,
        media,
        saved,
    } = save;
    server.engine.save(&profile, &media, saved).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn change_playlist(
    State(server): State<Arc<Server>>,
    Json(ChangePlaylist { profile, change }): Json<ChangePlaylist>,
) -> Result<Json<PlaylistVersion>> {
    let version = server.engine.change_playlist(&profile, &change).await?;
    Ok(Json(PlaylistVersion { version }))
}

pub async fn edit_playlists(
    State(server): State<Arc<Server>>,
    Json(EditPlaylists { profile, edit }): Json<EditPlaylists>,
) -> Result<Json<Edited>> {
    let playlist = server.engine.edit(&profile, &edit).await?;
    Ok(Json(Edited { playlist }))
}

#[derive(Debug, Deserialize)]
pub struct Of {
    output: OutputId,
}

pub async fn queue(
    State(server): State<Arc<Server>>,
    Query(Of { output }): Query<Of>,
) -> Result<Json<Queue>> {
    Ok(Json(server.engine.queue(&output).await?))
}

#[derive(Debug, Deserialize)]
pub struct Picture {
    url: String,
}

pub async fn art(
    State(server): State<Arc<Server>>,
    Query(Picture { url }): Query<Picture>,
) -> Result<Response> {
    let picture = server.engine.art(&url).await?;
    let kind = kind(&picture).ok_or(EngineError::NoPicture)?;
    let headers = [
        (CONTENT_TYPE, kind),
        (CACHE_CONTROL, "private, max-age=604800"),
    ];
    Ok((headers, picture).into_response())
}

/// What the picture is, whatever its sender says. Nothing else is passed on.
fn kind(picture: &[u8]) -> Option<&'static str> {
    match picture {
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [b'G', b'I', b'F', b'8', ..] => Some("image/gif"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some("image/webp"),
        _ => None,
    }
}

pub async fn setup(State(server): State<Arc<Server>>) -> Json<Setup> {
    let settings = server.engine.settings();
    let linked = settings.people.iter().filter_map(|person| {
        let account = person.sonos.as_ref()?;
        Some((account.serial, person.id.clone()))
    });
    Json(Setup {
        linked: linked.collect(),
        client_id: settings.client_id.map(String::from),
        redirect: server.public.redirect(),
        can_log_in: server.public.can_log_in(),
        agent_address: format!("{}{}", server.public.origin(), agent::PATH),
        has_agent: server.sessions.has_agent(),
    })
}

pub async fn change(
    State(server): State<Arc<Server>>,
    Json(change): Json<Change>,
) -> Result<StatusCode> {
    let engine = &server.engine;
    match change {
        Change::ClientId { client_id } => {
            let client = client_id.trim().to_owned();
            engine.set_client_id(client.parse().map_err(refused)?)?;
        }
        Change::AddPerson { name } => {
            if !(1..=LONGEST_NAME).contains(&name.trim().chars().count()) {
                let error = format!("a name has 1 to {LONGEST_NAME} letters");
                return Err(refused(error));
            }
            engine.add_person(&name)?;
        }
        Change::RemovePerson { profile } => engine.remove_person(&profile)?,
        Change::LogOut { profile } => engine.log_out(&profile)?,
        Change::VolumeCap { profile, cap } => engine.set_volume_cap(&profile, cap).await?,
        Change::RoomOwner { room, owner } => engine.set_room_owner(&room, owner.as_ref()).await?,
        Change::LinkSonos { profile, serial } => engine.link_sonos(&profile, serial).await?,
        Change::StopAgent => server.sessions.keep_agent_out()?,
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Lets an AI agent in, with a new key.
pub async fn agent_key(State(server): State<Arc<Server>>) -> Result<Json<AgentKey>> {
    let key = server.sessions.let_agent_in()?;
    Ok(Json(AgentKey { key }))
}

/// Changes a queue for a moment, so it is not a mere question.
pub async fn sonos_accounts(State(server): State<Arc<Server>>) -> Result<Json<Vec<SonosAccount>>> {
    Ok(Json(server.engine.sonos_accounts().await?))
}

pub async fn begin_spotify_login(
    State(server): State<Arc<Server>>,
    Json(BeginLogin { profile }): Json<BeginLogin>,
) -> Result<Json<LoginPage>> {
    if !server.public.can_log_in() {
        return Err(refused(
            "Spotify only comes back to an address with HTTPS. Set OTONARI_PUBLIC_URL to one",
        ));
    }
    let redirect = server.public.redirect();
    let page = server.engine.begin_login(&profile, &redirect)?;
    Ok(Json(LoginPage { url: page.into() }))
}

/// Spotify sends the browser here.
pub async fn finish_spotify_login(
    State(server): State<Arc<Server>>,
    RawQuery(query): RawQuery,
) -> (StatusCode, Html<String>) {
    let answer = server.engine.finish_login(&query.unwrap_or_default()).await;
    match answer {
        Ok(_) => (
            StatusCode::OK,
            page("You are logged in", "You can close this page now."),
        ),
        Err(error) => (
            StatusCode::BAD_REQUEST,
            page("That did not work", &sentence(error)),
        ),
    }
}

fn page(title: &str, text: &str) -> Html<String> {
    let text = escape(text);
    Html(format!(
        "<!doctype html><html lang=en><meta charset=utf-8><title>Otonari</title>\
         <meta name=viewport content='width=device-width'>\
         <link rel=stylesheet href=/auth/page.css>\
         <h1>{title}</h1><p>{text}</p><p><a href=/settings>Back to Otonari</a></p></html>"
    ))
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub async fn page_style() -> impl IntoResponse {
    let style = format!(
        "{}body{{background:var(--background);color:var(--text);font:16px system-ui;\
         display:grid;place-content:center;min-height:90vh;text-align:center}}\
         p{{color:var(--muted)}}a{{color:var(--accent-text)}}",
        otonari_design::css()
    );
    ([(CONTENT_TYPE, "text/css")], style)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pictures_are_passed_on() {
        assert_eq!(kind(b"\xff\xd8\xff\xe0rest"), Some("image/jpeg"));
        assert_eq!(kind(b"RIFF1234WEBPrest"), Some("image/webp"));
        for other in [&b"<svg onload=alert(1)>"[..], b"<html>", b""] {
            assert_eq!(kind(other), None);
        }
    }

    #[test]
    fn errors_cannot_add_to_the_page() {
        let Html(page) = page("Oh", "<script>alert(1)</script>");
        assert!(!page.contains("<script>") && page.contains("&lt;script&gt;"));
    }
}
