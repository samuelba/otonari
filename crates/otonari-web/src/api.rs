//! Talks to the server this page came from.

use std::fmt;

use gloo_net::http::{Request, Response};
use otonari_core::api::Problem;
use serde::Serialize;
use serde::de::DeserializeOwned;

const LOGGED_OUT: u16 = 401;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    LoggedOut,
    Unreachable,
    /// The server said why.
    Refused(String),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LoggedOut => f.write_str("Log in again"),
            Self::Unreachable => f.write_str("Otonari does not answer"),
            Self::Refused(error) => f.write_str(error),
        }
    }
}

type Result<T> = std::result::Result<T, Failure>;

pub async fn get<T: DeserializeOwned>(path: &str) -> Result<T> {
    let answer = Request::get(path).send().await;
    read(check(answer).await?).await
}

pub async fn post<T: DeserializeOwned>(path: &str, body: &impl Serialize) -> Result<T> {
    read(send(path, body).await?).await
}

/// For what has no answer besides whether it worked.
pub async fn tell(path: &str, body: &impl Serialize) -> Result<()> {
    send(path, body).await.map(|_| ())
}

/// Like [`tell`], but keeps apart a wrong password and a session that ended.
pub async fn log_in(password: String) -> Result<()> {
    let login = otonari_core::api::Login { password };
    let request = Request::post("/api/login").json(&login);
    let answer = request.map_err(|_| Failure::Unreachable)?.send().await;
    match answer {
        Ok(answer) if answer.ok() => Ok(()),
        Ok(answer) => Err(Failure::Refused(problem(&answer).await)),
        Err(_) => Err(Failure::Unreachable),
    }
}

async fn send(path: &str, body: &impl Serialize) -> Result<Response> {
    let request = Request::post(path).json(body);
    let answer = request.map_err(|_| Failure::Unreachable)?.send().await;
    check(answer).await
}

async fn check(answer: std::result::Result<Response, gloo_net::Error>) -> Result<Response> {
    let answer = answer.map_err(|_| Failure::Unreachable)?;
    if answer.ok() {
        return Ok(answer);
    }
    if answer.status() == LOGGED_OUT {
        return Err(Failure::LoggedOut);
    }
    Err(Failure::Refused(problem(&answer).await))
}

async fn read<T: DeserializeOwned>(answer: Response) -> Result<T> {
    let error = |_| Failure::Refused("Otonari gave an answer that makes no sense".into());
    answer.json().await.map_err(error)
}

async fn problem(answer: &Response) -> String {
    let problem = answer.json::<Problem>().await;
    // A proxy in front of the server answers in its own words.
    problem.map_or_else(
        |_| format!("Otonari does not answer ({})", answer.status()),
        |problem| problem.error,
    )
}

/// The address of a cover. The page only loads pictures from its own server.
pub fn art(url: &str) -> String {
    format!("/api/art?url={}", encode(url))
}

pub fn encode(text: &str) -> String {
    js_sys::encode_uri_component(text).into()
}

/// Puts `text` on the clipboard. Browsers only have one for pages with HTTPS.
pub async fn copy(text: &str) -> bool {
    let navigator = leptos::prelude::window().navigator();
    let has_one = js_sys::Reflect::get(&navigator, &"clipboard".into());
    if !has_one.is_ok_and(|clipboard| clipboard.is_object()) {
        return false;
    }
    let copied = navigator.clipboard().write_text(text);
    wasm_bindgen_futures::JsFuture::from(copied).await.is_ok()
}
