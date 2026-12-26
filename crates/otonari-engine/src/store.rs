//! Settings, logins, earlier searches and what Spotify refuses for now, on disk and readable only by
//! their owner.

use std::fs::{self, DirBuilder, File, OpenOptions, TryLockError};
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use otonari_core::{ProfileId, Searches};
use otonari_spotify::Tokens;
use otonari_spotify::quota::UsedUp;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::Settings;

#[derive(Debug, Clone)]
pub struct Store {
    directory: PathBuf,
}

impl Store {
    pub fn open(directory: impl Into<PathBuf>) -> io::Result<Self> {
        let directory = directory.into();
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(directory.join("logins"))?;
        Ok(Self { directory })
    }

    /// Claims the folder for this process, until the file is dropped. `None` when another one has
    /// it. Two engines would overwrite each other's logins.
    pub fn lock(&self) -> io::Result<Option<File>> {
        let file = File::create(self.directory.join("lock"))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(file)),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error),
        }
    }

    /// Fails for a damaged file instead of starting over, which would overwrite it later.
    pub fn settings(&self) -> io::Result<Settings> {
        Ok(read(&self.settings_path())?.unwrap_or_default())
    }

    pub fn save_settings(&self, settings: &Settings) -> io::Result<()> {
        write(&self.settings_path(), settings)
    }

    pub fn login(&self, profile: &ProfileId) -> io::Result<Option<Tokens>> {
        read(&self.login_path(profile))
    }

    pub fn save_login(&self, profile: &ProfileId, tokens: &Tokens) -> io::Result<()> {
        write(&self.login_path(profile), tokens)
    }

    pub fn delete_login(&self, profile: &ProfileId) -> io::Result<()> {
        match fs::remove_file(self.login_path(profile)) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    pub fn used_up(&self) -> io::Result<UsedUp> {
        Ok(read(&self.quota_path())?.unwrap_or_default())
    }

    pub fn save_used_up(&self, used_up: &UsedUp) -> io::Result<()> {
        write(&self.quota_path(), used_up)
    }

    pub fn searches(&self) -> io::Result<Searches> {
        Ok(read(&self.searches_path())?.unwrap_or_default())
    }

    pub fn save_searches(&self, searches: &Searches) -> io::Result<()> {
        write(&self.searches_path(), searches)
    }

    fn searches_path(&self) -> PathBuf {
        self.directory.join("searches.json")
    }

    fn quota_path(&self) -> PathBuf {
        self.directory.join("quota.json")
    }

    fn settings_path(&self) -> PathBuf {
        self.directory.join("settings.json")
    }

    fn login_path(&self, profile: &ProfileId) -> PathBuf {
        self.directory
            .join("logins")
            .join(format!("{profile}.json"))
    }
}

/// The value in the file at `path`, if there is one.
pub fn read<T: DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    let text = match fs::read(path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    serde_json::from_slice(&text).map(Some).map_err(|error| {
        // Only the place: the text around it may be a token.
        let place = format!("line {}, column {}", error.line(), error.column());
        io::Error::new(
            ErrorKind::InvalidData,
            format!("{} is damaged at {place}", path.display()),
        )
    })
}

pub fn write(path: &Path, value: &impl Serialize) -> io::Result<()> {
    replace(path, &serde_json::to_vec_pretty(value)?)
}

/// Replaces the file in one step, so that a crash leaves the old or the new one. Only its owner can
/// read it.
pub fn replace(path: &Path, content: &[u8]) -> io::Result<()> {
    let new = path.with_extension("new");
    put(&new, content)?.sync_all()?;
    fs::rename(&new, path)?;
    path.parent()
        .map_or(Ok(()), |parent| File::open(parent)?.sync_all())
}

/// Writes a file that only its owner can read. A crash may damage it.
pub fn put(path: &Path, content: &[u8]) -> io::Result<File> {
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(content)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn tokens() -> Tokens {
        serde_json::from_str(r#"{"access":"a","refresh":"r","access_until":1,"authorized_at":1}"#)
            .unwrap()
    }

    #[test]
    fn logins_are_private_and_can_be_forgotten() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().join("otonari")).unwrap();
        let kids = "kids".parse().unwrap();
        assert_eq!(store.login(&kids).unwrap(), None);
        store.save_login(&kids, &tokens()).unwrap();
        assert_eq!(store.login(&kids).unwrap(), Some(tokens()));
        let mode = |path: &str| {
            let path = directory.path().join("otonari").join(path);
            fs::metadata(path).unwrap().permissions().mode() & 0o777
        };
        assert_eq!(mode("logins"), 0o700);
        assert_eq!(mode("logins/kids.json"), 0o600);
        store.delete_login(&kids).unwrap();
        store.delete_login(&kids).unwrap();
        assert_eq!(store.login(&kids).unwrap(), None);
    }

    #[test]
    fn a_folder_has_one_user() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::open(folder.path()).unwrap();
        let first = store.lock().unwrap();
        assert!(first.is_some());
        assert!(store.lock().unwrap().is_none());
        drop(first);
        assert!(store.lock().unwrap().is_some());
    }

    #[test]
    fn a_damaged_file_is_kept_and_not_quoted() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        assert_eq!(store.settings().unwrap(), Settings::default());
        let path = directory.path().join("settings.json");
        fs::write(&path, r#"{"client_id": "secret-thing"}"#).unwrap();
        let error = store.settings().unwrap_err().to_string();
        assert!(
            error.contains("damaged") && !error.contains("secret"),
            "{error}"
        );
        assert!(path.exists());
    }
}
