//! Logging in with PKCE, which needs no client secret.

use std::fmt;
use std::str::FromStr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;

use crate::SpotifyError;
use crate::error::check;

/// Spotify ends every login after this long. Refreshing does not extend it.
const LOGIN_LIFETIME: Duration = Duration::from_secs(180 * 24 * 60 * 60);
/// Access tokens are replaced this long before they run out.
const EARLY: u64 = 60;
const TIMEOUT: Duration = Duration::from_secs(15);

const SCOPES: &str = "playlist-modify-private playlist-modify-public playlist-read-collaborative \
    playlist-read-private user-follow-modify user-follow-read user-library-modify \
    user-library-read user-modify-playback-state user-read-playback-state user-read-recently-played user-top-read";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("a Spotify client ID has 32 digits and letters from a to f")]
pub struct InvalidClientId;

/// The ID of the user's own app in the Spotify dashboard. Not a secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ClientId(String);

impl FromStr for ClientId {
    type Err = InvalidClientId;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let text = text.trim();
        if text.len() == 32 && text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            Ok(Self(text.to_ascii_lowercase()))
        } else {
            Err(InvalidClientId)
        }
    }
}

impl TryFrom<String> for ClientId {
    type Error = InvalidClientId;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<ClientId> for String {
    fn from(id: ClientId) -> Self {
        id.0
    }
}

/// Where Spotify is. Only tests use another place.
#[derive(Debug, Clone)]
pub struct Endpoints {
    pub accounts: String,
    pub api: String,
    /// Where shared links lead.
    pub open: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            accounts: "https://accounts.spotify.com".into(),
            api: "https://api.spotify.com/v1".into(),
            open: "https://open.spotify.com".into(),
        }
    }
}

/// One account's login. Anyone who has this can use the account, so it is stored like a password.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tokens {
    pub(crate) access: String,
    pub(crate) refresh: String,
    /// Unix time in seconds.
    pub(crate) access_until: u64,
    /// When the person logged in, in Unix seconds.
    authorized_at: u64,
}

impl fmt::Debug for Tokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Tokens")
            .field("access_until", &self.access_until)
            .field("authorized_at", &self.authorized_at)
            .finish_non_exhaustive()
    }
}

impl Tokens {
    /// When the person has to log in again, in Unix seconds.
    pub const fn login_until(&self) -> u64 {
        self.authorized_at + LOGIN_LIFETIME.as_secs()
    }

    pub(crate) fn is_stale(&self) -> bool {
        now() + EARLY >= self.access_until
    }

    pub(crate) async fn refreshed(
        &self,
        http: &reqwest::Client,
        endpoints: &Endpoints,
        client: &ClientId,
    ) -> Result<Self, SpotifyError> {
        let form = [
            ("grant_type", "refresh_token"),
            ("refresh_token", &self.refresh),
            ("client_id", &client.0),
        ];
        let answer = request_tokens(http, endpoints, &form).await?;
        Ok(Self {
            access: answer.access_token,
            refresh: answer.refresh_token.unwrap_or_else(|| self.refresh.clone()),
            access_until: now() + answer.expires_in,
            authorized_at: self.authorized_at,
        })
    }
}

/// A login that waits for the person to agree in the browser.
#[derive(Clone)]
pub struct Login {
    client: ClientId,
    redirect: String,
    verifier: String,
    state: String,
}

impl fmt::Debug for Login {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Login")
            .field("redirect", &self.redirect)
            .finish_non_exhaustive()
    }
}

impl Login {
    /// `redirect` must be written exactly as in the Spotify dashboard.
    pub fn new(client: ClientId, redirect: impl Into<String>) -> Self {
        Self {
            client,
            redirect: redirect.into(),
            verifier: secret(),
            state: secret(),
        }
    }

    /// Tells logins apart when several wait at once.
    pub fn state(&self) -> &str {
        &self.state
    }

    /// The page to open in the browser. Always shows whose account it is, because a browser that is
    /// still logged in would otherwise connect the wrong person.
    pub fn url(&self, endpoints: &Endpoints) -> Result<Url, SpotifyError> {
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(&self.verifier));
        Url::parse_with_params(
            &format!("{}/authorize", endpoints.accounts),
            [
                ("client_id", self.client.0.as_str()),
                ("response_type", "code"),
                ("redirect_uri", &self.redirect),
                ("code_challenge_method", "S256"),
                ("code_challenge", &challenge),
                ("state", &self.state),
                ("scope", SCOPES),
                ("show_dialog", "true"),
            ],
        )
        .map_err(|error| SpotifyError::Unexpected(error.to_string()))
    }

    /// Takes the query of the page Spotify sent the browser back to.
    pub async fn finish(
        self,
        http: &reqwest::Client,
        endpoints: &Endpoints,
        query: &str,
    ) -> Result<Tokens, SpotifyError> {
        let find = |name: &str| {
            url::form_urlencoded::parse(query.as_bytes())
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.into_owned())
        };
        if find("state").as_deref() != Some(&self.state) {
            return Err(SpotifyError::WrongLogin);
        }
        if let Some(error) = find("error") {
            return Err(SpotifyError::LoginRefused(error));
        }
        let code = find("code")
            .ok_or_else(|| SpotifyError::LoginRefused("no code in the answer".into()))?;
        let form = [
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", &self.redirect),
            ("client_id", &self.client.0),
            ("code_verifier", &self.verifier),
        ];
        let answer = request_tokens(http, endpoints, &form).await?;
        let refresh = answer
            .refresh_token
            .ok_or_else(|| SpotifyError::Unexpected("no refresh token".into()))?;
        Ok(Tokens {
            access: answer.access_token,
            refresh,
            access_until: now() + answer.expires_in,
            authorized_at: now(),
        })
    }
}

#[derive(Deserialize)]
struct TokenAnswer {
    access_token: String,
    expires_in: u64,
    refresh_token: Option<String>,
}

#[derive(Default, Deserialize)]
struct TokenError {
    #[serde(default)]
    error: String,
    #[serde(default)]
    error_description: String,
}

async fn request_tokens(
    http: &reqwest::Client,
    endpoints: &Endpoints,
    form: &[(&str, &str)],
) -> Result<TokenAnswer, SpotifyError> {
    let response = http
        .post(format!("{}/api/token", endpoints.accounts))
        .timeout(TIMEOUT)
        .form(form)
        .send()
        .await?;
    if response.status() == StatusCode::BAD_REQUEST {
        let TokenError {
            error,
            error_description,
        } = response.json().await.unwrap_or_default();
        return Err(if error == "invalid_grant" {
            SpotifyError::LoginExpired
        } else {
            SpotifyError::LoginRefused(format!("{error} {error_description}").trim().to_owned())
        });
    }
    Ok(check(response).await?.json().await?)
}

fn secret() -> String {
    let mut bytes = [0; 48];
    getrandom::fill(&mut bytes).expect("the system has a random number generator");
    URL_SAFE_NO_PAD.encode(bytes)
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login() -> Login {
        let client = "0123456789abcdef0123456789abcdef".parse().unwrap();
        Login::new(client, "http://127.0.0.1:43821/auth/spotify/callback")
    }

    #[test]
    fn client_ids_are_checked() {
        assert!(
            " 0123456789ABCDEF0123456789abcdef "
                .parse::<ClientId>()
                .is_ok()
        );
        for text in ["", "0123", "0123456789abcdef0123456789abcdeg"] {
            assert_eq!(text.parse::<ClientId>(), Err(InvalidClientId));
        }
    }

    #[test]
    fn the_page_carries_the_challenge_but_not_the_verifier() {
        let login = login();
        let url = login.url(&Endpoints::default()).unwrap();
        let get = |name: &str| {
            url.query_pairs()
                .find(|(key, _)| key == name)
                .unwrap()
                .1
                .into_owned()
        };
        let digest = URL_SAFE_NO_PAD.decode(get("code_challenge")).unwrap();
        assert_eq!(digest, Sha256::digest(&login.verifier).as_slice());
        assert_eq!(get("redirect_uri"), login.redirect);
        assert_eq!(get("state"), login.state);
        assert!((43..=128).contains(&login.verifier.len()));
        assert!(!url.as_str().contains(&login.verifier));
    }

    #[test]
    fn every_login_is_different() {
        assert_ne!(login().state, login().state);
        assert_ne!(login().verifier, login().verifier);
    }

    #[test]
    fn secrets_stay_out_of_logs() {
        let tokens = Tokens {
            access: "secret-access".into(),
            refresh: "secret-refresh".into(),
            access_until: 1,
            authorized_at: 0,
        };
        let login = login();
        let text = format!("{tokens:?} {login:?}");
        assert!(!text.contains("secret"));
        assert!(!text.contains(&login.verifier) && !text.contains(&login.state));
        assert_eq!(tokens.login_until(), 15_552_000);
        assert!(tokens.is_stale());
    }
}
