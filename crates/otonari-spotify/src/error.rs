//! What can go wrong, by what the user or the engine has to do about it.

use std::time::Duration;

use otonari_core::MediaKind;
use reqwest::{Response, StatusCode, header::RETRY_AFTER};
use serde::Deserialize;

#[derive(Debug, thiserror::Error)]
pub enum SpotifyError {
    #[error("cannot reach Spotify")]
    Unreachable(#[source] reqwest::Error),
    #[error("Spotify sent something unexpected: {0}")]
    Unexpected(String),
    #[error("the Spotify login has expired or was revoked, log in again")]
    LoginExpired,
    /// The login is older than something Otonari can do.
    #[error("this needs a new permission: log out of Spotify in the settings, and log in again")]
    MissingPermission,
    #[error("the Spotify login was not finished: {0}")]
    LoginRefused(String),
    #[error("this answer does not belong to the login that was started")]
    WrongLogin,
    #[error("too many requests, Spotify asks to wait {} s", .0.as_secs())]
    RateLimited(Duration),
    /// The allowance for this kind of request is used up. Asking again makes it worse.
    #[error("Spotify is taking a break, back in {}", span(*.0))]
    QuotaExceeded(Duration),
    /// Its own playlists, and those that are private to somebody else.
    #[error("Spotify does not show apps what is in this playlist. It may still play")]
    Hidden,
    #[error("no station can be made for this, because too few playlists go with it")]
    NoStation,
    #[error("choose at most {0} songs at once")]
    TooMany(usize),
    /// Trying again would add the first ones twice.
    #[error("not all songs were added to the playlist: {0}")]
    Incomplete(Box<Self>),
    #[error("not possible with {}s", .0.as_str())]
    Unsupported(MediaKind),
    /// Its servers fail for now. It may still have done what it was asked to.
    #[error("Spotify has a problem right now ({0})")]
    Down(u16),
    #[error("Spotify refused ({status}): {message}")]
    Refused { status: u16, message: String },
}

impl From<reqwest::Error> for SpotifyError {
    fn from(error: reqwest::Error) -> Self {
        let error = error.without_url();
        if error.is_decode() {
            Self::Unexpected(error.to_string())
        } else {
            Self::Unreachable(error)
        }
    }
}

#[derive(Default, Deserialize)]
struct Body {
    #[serde(default)]
    error: Reason,
}

#[derive(Default, Deserialize)]
struct Reason {
    #[serde(default)]
    message: String,
    #[serde(default)]
    reason: String,
}

/// Rounded up, so that nobody comes back too early.
fn span(wait: Duration) -> String {
    let seconds = wait.as_secs();
    match seconds.div_ceil(60) {
        0 | 1 => format!("{} s", seconds.max(1)),
        minutes @ 2..=90 => format!("{minutes} min"),
        minutes => format!("{} h", minutes.div_ceil(60)),
    }
}

const DEFAULT_WAIT: Duration = Duration::from_secs(5);
/// What Spotify says when a login does not include a permission.
const NO_PERMISSION: &str = "Insufficient client scope";

/// Passes a success on and explains anything else.
pub(crate) async fn check(response: Response) -> Result<Response, SpotifyError> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let wait = response
        .headers()
        .get(RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse().ok())
        .map_or(DEFAULT_WAIT, Duration::from_secs);
    let Reason { message, reason } = response.json::<Body>().await.unwrap_or_default().error;
    Err(match status {
        StatusCode::TOO_MANY_REQUESTS if reason == "QUOTA_EXCEEDED" => {
            SpotifyError::QuotaExceeded(wait)
        }
        StatusCode::TOO_MANY_REQUESTS => SpotifyError::RateLimited(wait),
        StatusCode::FORBIDDEN if message == NO_PERMISSION => SpotifyError::MissingPermission,
        StatusCode::INTERNAL_SERVER_ERROR
        | StatusCode::BAD_GATEWAY
        | StatusCode::SERVICE_UNAVAILABLE
        | StatusCode::GATEWAY_TIMEOUT => SpotifyError::Down(status.as_u16()),
        _ => SpotifyError::Refused {
            status: status.as_u16(),
            message: if message.is_empty() { reason } else { message },
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_break_is_told_in_words() {
        let told = |seconds| SpotifyError::QuotaExceeded(Duration::from_secs(seconds)).to_string();
        assert_eq!(told(0), "Spotify is taking a break, back in 1 s");
        assert_eq!(told(60), "Spotify is taking a break, back in 60 s");
        assert_eq!(told(2593), "Spotify is taking a break, back in 44 min");
        assert_eq!(told(68_000), "Spotify is taking a break, back in 19 h");
    }
}
