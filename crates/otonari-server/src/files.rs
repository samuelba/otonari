//! The web app itself.

use std::io;
use std::path::Path;

use axum::extract::Request;
use axum::http::header::CACHE_CONTROL;
use axum::http::{HeaderValue, StatusCode};
use axum::middleware::{Next, from_fn};
use axum::response::{Html, IntoResponse as _, Response};
use axum::routing::{Router, get};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use sha2::{Digest as _, Sha256};
use tower_http::services::ServeDir;

use crate::config::Public;

#[derive(Debug)]
pub struct Files {
    folder: ServeDir,
    index: String,
    policy: HeaderValue,
}

impl Files {
    pub fn open(folder: &Path, public: &Public) -> io::Result<Self> {
        let index = std::fs::read_to_string(folder.join("index.html"))?;
        Ok(Self {
            folder: ServeDir::new(folder)
                .append_index_html_on_directories(false)
                .precompressed_br()
                .precompressed_gzip(),
            policy: policy(&index, public),
            index,
        })
    }

    pub const fn policy(&self) -> &HeaderValue {
        &self.policy
    }

    pub fn router<S: Clone + Send + Sync + 'static>(&self) -> Router<S> {
        let index = self.index.clone();
        let page = get(async move |request: Request| page(&index, request.uri().path()));
        let files = Router::new().fallback_service(self.folder.clone().fallback(page));
        files.layer(from_fn(remember))
    }
}

/// Pages have their own addresses, but all of them are the same file.
fn page(index: &str, path: &str) -> Response {
    let is_file = path
        .rsplit('/')
        .next()
        .is_some_and(|name| name.contains('.'));
    // Agents look there for ways to log in, and would take the page for an answer.
    if is_file || path.starts_with("/.well-known/") {
        return StatusCode::NOT_FOUND.into_response();
    }
    Html(index.to_owned()).into_response()
}

/// Files with a hash in their name never change. Browsers have to ask about all others, or they
/// would keep an old web app.
async fn remember(request: Request, next: Next) -> Response {
    let is_hashed = has_hash(request.uri().path());
    let mut answer = next.run(request).await;
    let rule = if is_hashed && answer.status().is_success() {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    let headers = answer.headers_mut();
    headers.insert(CACHE_CONTROL, HeaderValue::from_static(rule));
    answer
}

fn has_hash(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or_default();
    name.split(['-', '_', '.']).any(|part| {
        part.len() == 16
            && part
                .bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
    })
}

/// Only the web app's own code runs, and it only talks to this server.
fn policy(index: &str, public: &Public) -> HeaderValue {
    let scripts: Vec<_> = inline_scripts(index)
        .map(|script| {
            let hash = STANDARD.encode(Sha256::digest(script.as_bytes()));
            format!(" 'sha256-{hash}'")
        })
        .collect();
    let scripts = scripts.concat();
    // Older browsers do not count a WebSocket as `self`.
    let socket = public.origin().replacen("http", "ws", 1);
    let policy = format!(
        "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'{scripts}; style-src 'self'; \
         img-src 'self'; font-src 'self'; connect-src 'self' {socket}; manifest-src 'self'; \
         worker-src 'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'"
    );
    policy.parse().expect("hashes and origins are plain text")
}

fn inline_scripts(index: &str) -> impl Iterator<Item = &str> {
    index.split("<script").skip(1).filter_map(|rest| {
        let (tag, rest) = rest.split_once('>')?;
        let (script, _) = rest.split_once("</script>")?;
        (!tag.contains("src=")).then_some(script)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_scripts_run() {
        let index = "<head><script type=\"module\">start()</script>\
                     <script src=\"/a.js\"></script></head>";
        assert_eq!(inline_scripts(index).collect::<Vec<_>>(), ["start()"]);
        let public = "https://otonari.example.com".parse().unwrap();
        let policy = policy(index, &public);
        let policy = policy.to_str().unwrap();
        let hash = STANDARD.encode(Sha256::digest(b"start()"));
        assert!(policy.contains(&format!("'wasm-unsafe-eval' 'sha256-{hash}';")));
        assert!(policy.contains("connect-src 'self' wss://otonari.example.com;"));
        assert!(!policy.contains("unsafe-inline"));
    }

    #[test]
    fn hashed_names_are_told_from_others() {
        for name in [
            "/otonari-web-0123456789abcdef.js",
            "/otonari-web-0123456789abcdef_bg.wasm",
            "/style-fedcba9876543210.css",
        ] {
            assert!(has_hash(name), "{name}");
        }
        for name in ["/", "/index.html", "/sw.js", "/0123456789abcdef/sw.js"] {
            assert!(!has_hash(name), "{name}");
        }
    }
}
