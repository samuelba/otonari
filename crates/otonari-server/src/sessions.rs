//! Who is logged in to the web app. Survives a restart.

use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use otonari_engine::store;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::password::Password;

const DAY: u64 = 24 * 60 * 60;
/// A session ends when nobody has used it for this long.
pub const LASTS: u64 = 30 * DAY;
/// More than any household has browsers. The oldest one goes.
const MOST: usize = 200;

/// On disk. Whoever reads it cannot log in with it: it only has hashes.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Stored {
    password: String,
    /// When each session ends, in Unix seconds, by the hash of its token.
    sessions: BTreeMap<String, u64>,
}

#[derive(Debug)]
pub struct Sessions {
    path: PathBuf,
    password: Password,
    stored: Mutex<Stored>,
}

impl Sessions {
    /// Keeps the sessions in the file at `path`, unless the password is another one now.
    pub fn open(path: PathBuf, password: &str) -> anyhow::Result<Self> {
        let stored: Option<Stored> = store::read(&path)?;
        let stored = stored.unwrap_or_default();
        let password = Password::new(password, Some(&stored.password))?;
        let stored = if stored.password == password.as_hash() {
            stored
        } else {
            Stored {
                password: password.as_hash().to_owned(),
                sessions: BTreeMap::new(),
            }
        };
        store::write(&path, &stored)?;
        Ok(Self {
            path,
            password,
            stored: Mutex::new(stored),
        })
    }

    pub const fn password(&self) -> &Password {
        &self.password
    }

    /// The secret of a new session.
    pub fn begin(&self) -> io::Result<String> {
        let mut bytes = [0; 32];
        getrandom::fill(&mut bytes).expect("the system has a random number generator");
        let token = hex(&bytes);
        let mut stored = self.stored();
        let now = now();
        stored.sessions.retain(|_, until| *until > now);
        while stored.sessions.len() >= MOST {
            let oldest = stored.sessions.iter().min_by_key(|(_, until)| **until);
            let Some(oldest) = oldest.map(|(id, _)| id.clone()) else {
                break;
            };
            stored.sessions.remove(&oldest);
        }
        stored.sessions.insert(id(&token), now + LASTS);
        store::write(&self.path, &*stored)?;
        Ok(token)
    }

    pub fn is_valid(&self, token: &str) -> bool {
        let until = self.stored().sessions.get(&id(token)).copied();
        until.is_some_and(|until| until > now())
    }

    /// Lets a session last longer again. Tells whether anything changed, at most once a day.
    pub fn renew(&self, token: &str) -> io::Result<bool> {
        let mut stored = self.stored();
        let now = now();
        let Some(until) = stored.sessions.get_mut(&id(token)) else {
            return Ok(false);
        };
        if *until <= now || *until > now + LASTS - DAY {
            return Ok(false);
        }
        *until = now + LASTS;
        store::write(&self.path, &*stored)?;
        Ok(true)
    }

    pub fn end(&self, token: &str) -> io::Result<()> {
        let mut stored = self.stored();
        if stored.sessions.remove(&id(token)).is_some() {
            store::write(&self.path, &*stored)?;
        }
        Ok(())
    }

    fn stored(&self) -> MutexGuard<'_, Stored> {
        self.stored.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Tokens are random, so a fast hash is enough. Looking a hash up also tells nothing about a token
/// by how long it takes.
fn id(token: &str) -> String {
    hex(&Sha256::digest(token.as_bytes()))
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

fn now() -> u64 {
    let elapsed = SystemTime::now().duration_since(UNIX_EPOCH);
    elapsed.unwrap_or_default().as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASSWORD: &str = "correct horse";

    fn open(folder: &tempfile::TempDir, password: &str) -> Sessions {
        Sessions::open(folder.path().join("sessions.json"), password).unwrap()
    }

    #[test]
    fn a_session_survives_a_restart_but_not_a_new_password() {
        let folder = tempfile::tempdir().unwrap();
        let sessions = open(&folder, PASSWORD);
        let token = sessions.begin().unwrap();
        assert!(sessions.is_valid(&token) && !sessions.is_valid("guess"));
        assert!(open(&folder, PASSWORD).is_valid(&token));
        assert!(!open(&folder, "another horse").is_valid(&token));
        assert!(!open(&folder, PASSWORD).is_valid(&token), "gone for good");
    }

    #[test]
    fn the_file_has_no_secrets() {
        let folder = tempfile::tempdir().unwrap();
        let token = open(&folder, PASSWORD).begin().unwrap();
        let text = std::fs::read_to_string(folder.path().join("sessions.json")).unwrap();
        assert!(!text.contains(&token) && !text.contains(PASSWORD));
    }

    #[test]
    fn a_session_ends_when_it_is_not_used() {
        let folder = tempfile::tempdir().unwrap();
        let sessions = open(&folder, PASSWORD);
        let token = sessions.begin().unwrap();
        let set = |until| *sessions.stored().sessions.get_mut(&id(&token)).unwrap() = until;
        assert!(!sessions.renew(&token).unwrap(), "it is new");
        set(now() + DAY);
        assert!(sessions.renew(&token).unwrap());
        assert_eq!(sessions.stored().sessions[&id(&token)], now() + LASTS);
        set(now());
        assert!(!sessions.is_valid(&token) && !sessions.renew(&token).unwrap());
        sessions.end(&token).unwrap();
        assert!(sessions.stored().sessions.is_empty());
    }

    #[test]
    fn there_is_an_end_to_how_many_there_are() {
        let folder = tempfile::tempdir().unwrap();
        let sessions = open(&folder, PASSWORD);
        let many = (0..MOST as u64).map(|n| (n.to_string(), now() + 100 + n));
        sessions.stored().sessions = many.collect();
        let token = sessions.begin().unwrap();
        assert!(sessions.is_valid(&token));
        let stored = sessions.stored();
        assert_eq!(stored.sessions.len(), MOST);
        assert!(!stored.sessions.contains_key("0"));
    }
}
