//! Checks every request before anything else happens, and tells browsers what the web app may do.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use axum::extract::{ConnectInfo, Request, State};
use axum::http::header::{
    CACHE_CONTROL, CONTENT_SECURITY_POLICY, COOKIE, HOST, HeaderName, ORIGIN, REFERRER_POLICY,
    UPGRADE, X_CONTENT_TYPE_OPTIONS,
};
use axum::http::uri::Authority;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse as _, Response};

use crate::api::ApiError;
use crate::sessions::LASTS;
use crate::{Server, agent};

const FORWARDED_FOR: HeaderName = HeaderName::from_static("x-forwarded-for");
/// For health checks, which know no address and no password.
pub const HEALTH: &str = "/api/health";
/// What works without a session. Spotify's answer has a secret of its own, and may come back to
/// another browser than the one with the session: a web app on the home screen has its own cookies.
const OPEN: [&str; 4] = [
    HEALTH,
    "/api/login",
    "/auth/spotify/callback",
    "/auth/page.css",
];

/// The secret of the session a request belongs to.
#[derive(Debug, Clone)]
pub struct Token(pub String);

pub async fn guard(
    State(server): State<Arc<Server>>,
    mut request: Request,
    next: Next,
) -> Response {
    let answer = match check(&server, &request) {
        Err(error) => error.into_response(),
        Ok(token) => {
            if let Some(token) = token {
                request.extensions_mut().insert(token);
            }
            next.run(request).await
        }
    };
    protect(&server, answer)
}

fn check(server: &Server, request: &Request) -> Result<Option<Token>, ApiError> {
    let path = request.uri().path();
    if path == HEALTH {
        return Ok(None);
    }
    let headers = request.headers();
    let get = |name| headers.get(name).and_then(|value| value.to_str().ok());
    let host = get(HOST).or(request.uri().authority().map(Authority::as_str));
    // Another website could have its name point here.
    if !host.is_some_and(|host| host.eq_ignore_ascii_case(server.public.host())) {
        let error = format!("Open Otonari at {}", server.public.origin());
        return Err(ApiError(StatusCode::MISDIRECTED_REQUEST, error));
    }
    let only_reads = matches!(*request.method(), Method::GET | Method::HEAD);
    let origin = get(ORIGIN);
    // An agent is no browser. It has a key instead, which no website can send for it.
    let is_agent = path == agent::PATH;
    let is_ours = origin == Some(server.public.origin().as_str())
        || (is_agent && !headers.contains_key(ORIGIN));
    if !is_ours && (is_agent || !only_reads || headers.contains_key(UPGRADE)) {
        let error = "This request came from another website".to_owned();
        return Err(ApiError(StatusCode::FORBIDDEN, error));
    }
    let token = cookie(headers, server.cookie_name());
    let token = token.filter(|token| server.sessions.is_valid(token));
    let is_private = ["/api/", "/auth/"].iter().any(|one| path.starts_with(one));
    if token.is_none() && is_private && !OPEN.contains(&path) {
        let error = "Log in first".to_owned();
        return Err(ApiError(StatusCode::UNAUTHORIZED, error));
    }
    Ok(token.map(|token| Token(token.to_owned())))
}

fn protect(server: &Server, mut answer: Response) -> Response {
    let headers = answer.headers_mut();
    headers.insert(CONTENT_SECURITY_POLICY, server.files.policy().clone());
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    let opener = HeaderName::from_static("cross-origin-opener-policy");
    headers.insert(opener, HeaderValue::from_static("same-origin"));
    let resource = HeaderName::from_static("cross-origin-resource-policy");
    headers.insert(resource, HeaderValue::from_static("same-origin"));
    let permissions = HeaderName::from_static("permissions-policy");
    let nothing = HeaderValue::from_static("camera=(), geolocation=(), microphone=()");
    headers.insert(permissions, nothing);
    headers
        .entry(CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-store"));
    answer
}

fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let cookies = headers.get_all(COOKIE).iter();
    let cookies = cookies.filter_map(|cookies| cookies.to_str().ok());
    cookies
        .flat_map(|cookies| cookies.split(';'))
        .filter_map(|cookie| cookie.trim().split_once('='))
        .find(|(found, _)| *found == name)
        .map(|(_, value)| value)
}

impl Server {
    /// A browser accepts the first one only over HTTPS and from this very host.
    fn cookie_name(&self) -> &'static str {
        if self.public.is_secure() {
            "__Host-otonari"
        } else {
            "otonari"
        }
    }

    /// Has the browser keep `token`, or forget it.
    pub fn set_cookie(&self, token: Option<&str>) -> HeaderValue {
        let secure = if self.public.is_secure() {
            "; Secure"
        } else {
            ""
        };
        let name = self.cookie_name();
        let (token, age) = token.map_or(("", 0), |token| (token, LASTS));
        let cookie =
            format!("{name}={token}; Path=/; Max-Age={age}; HttpOnly; SameSite=Strict{secure}");
        cookie.parse().expect("tokens are hexadecimal")
    }

    /// Who asks. A proxy adds the address it sees to the end of what it was told.
    pub fn client(&self, connection: &ConnectInfo<SocketAddr>, headers: &HeaderMap) -> IpAddr {
        let forwarded = headers.get_all(FORWARDED_FOR).iter().next_back();
        let forwarded = forwarded
            .filter(|_| self.trust_proxy)
            .and_then(|chain| chain.to_str().ok()?.rsplit(',').next()?.trim().parse().ok());
        forwarded.unwrap_or_else(|| connection.0.ip())
    }
}
