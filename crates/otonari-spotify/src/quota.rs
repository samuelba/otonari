//! What Spotify answers no more for now. It counts the requests of all accounts together, but some
//! kinds of requests apart from others, and does not tell which.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::Method;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

/// Whatever should take longer was noted while the clock was wrong.
const LONGEST: Duration = Duration::from_secs(24 * 60 * 60);

/// Until when each kind of request is refused, in Unix milliseconds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct UsedUp(BTreeMap<String, u64>);

/// Clones share everything.
#[derive(Debug, Clone, Default)]
pub struct Quota(Arc<watch::Sender<UsedUp>>);

impl Quota {
    pub fn new(used_up: UsedUp) -> Self {
        Self(Arc::new(watch::Sender::new(used_up)))
    }

    /// What must be stored again whenever it changes: a new start does not end the wait.
    pub fn changes(&self) -> watch::Receiver<UsedUp> {
        self.0.subscribe()
    }

    /// For an app that may have an allowance of its own.
    pub fn forget(&self) {
        self.0.send_replace(UsedUp::default());
    }

    /// How long `kind` still has to wait.
    pub(crate) fn left(&self, kind: &str) -> Option<Duration> {
        let until = *self.0.borrow().0.get(kind)?;
        left(until, now_ms())
    }

    /// A shorter wait does not end a longer one.
    pub(crate) fn use_up(&self, kind: &str, wait: Duration) {
        let now = now_ms();
        let wait = u64::try_from(wait.min(LONGEST).as_millis()).unwrap_or(u64::MAX);
        self.0.send_modify(|UsedUp(all)| {
            all.retain(|_, until| left(*until, now).is_some());
            let until = all.entry(kind.to_owned()).or_default();
            *until = now.saturating_add(wait).max(*until);
        });
    }
}

fn left(until: u64, now: u64) -> Option<Duration> {
    let left = Duration::from_millis(until.saturating_sub(now));
    (!left.is_zero() && left <= LONGEST).then_some(left)
}

/// Requests that differ only in what they ask about are the same kind.
pub(crate) fn kind(method: &Method, path: &str) -> String {
    let mut parts: Vec<_> = path.trim_start_matches('/').split('/').collect();
    if let [first, id, ..] = &mut parts[..]
        && *first != "me"
    {
        *id = "*";
    }
    format!("{method} /{}", parts.join("/"))
}

fn now_ms() -> u64 {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_do_not_name_what_they_ask_about() {
        let get = |path| kind(&Method::GET, path);
        assert_eq!(get("/playlists/37i9/items"), "GET /playlists/*/items");
        assert_eq!(get("/tracks/37i9"), "GET /tracks/*");
        assert_eq!(get("/me/player/devices"), "GET /me/player/devices");
        assert_eq!(get("/search"), "GET /search");
        assert_ne!(get("/me/player"), kind(&Method::PUT, "/me/player"));
    }

    #[test]
    fn a_wait_ends_by_itself_and_never_early() {
        let past = UsedUp(BTreeMap::from([("GET /me".into(), 1)]));
        let quota = Quota::new(past);
        assert_eq!(quota.left("GET /me"), None);
        quota.use_up("GET /search", Duration::from_secs(60));
        quota.use_up("GET /search", Duration::from_secs(1));
        assert!(quota.left("GET /search") > Some(Duration::from_secs(50)));
        let all = quota.changes().borrow().0.len();
        assert_eq!(all, 1, "what is over is not stored");
    }

    #[test]
    fn a_wrong_clock_does_not_block_for_years() {
        let far = UsedUp(BTreeMap::from([("GET /me".into(), u64::MAX)]));
        let quota = Quota::new(far);
        assert_eq!(quota.left("GET /me"), None);
        quota.use_up("GET /me", Duration::from_secs(60));
        assert!(quota.left("GET /me") <= Some(Duration::from_secs(60)));
    }
}
