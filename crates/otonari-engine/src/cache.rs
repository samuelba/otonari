//! Covers and lists from Spotify, on disk, so that a new start does not ask for all of them again.
//! Without them everything only takes longer, so nothing here ever fails.

use std::collections::HashMap;
use std::fs::{self, DirBuilder, File, FileTimes};
use std::io::{self, ErrorKind, Read as _};
use std::os::unix::fs::DirBuilderExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Once, Weak};
use std::time::{Duration, SystemTime};

use otonari_core::{Answer, ProfileId, Query};
use sha2::{Digest as _, Sha256};
use tokio::sync::Notify;
use tokio::task::spawn_blocking;

use crate::EngineError;
use crate::art::kind;
use crate::engine::lock;
use crate::store::{put, replace};

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const COVERS: Limits = Limits {
    // About as long as Spotify's servers allow. Its terms want nothing to be kept forever.
    age: Duration::from_secs(180 * DAY.as_secs()),
    unused: Duration::from_secs(30 * DAY.as_secs()),
    bytes: 200 * 1024 * 1024,
};
const LISTS: Limits = Limits {
    age: Duration::from_secs(12 * 60 * 60),
    unused: Duration::MAX,
    // Of each person.
    bytes: 10 * 1024 * 1024,
};
/// How much may be added before old files are looked for again.
const ADDED: u64 = 16 * 1024 * 1024;

/// What is over any of these is deleted.
#[derive(Debug, Clone, Copy)]
struct Limits {
    age: Duration,
    unused: Duration,
    bytes: u64,
}

/// Clones share everything. Keeps nothing without a folder.
#[derive(Debug, Clone)]
pub struct Cache(Option<Arc<Disk>>);

/// A file was modified when it was downloaded, and accessed when it was last used.
#[derive(Debug)]
struct Disk {
    folder: PathBuf,
    /// Held while a cover is downloaded and written, so that others wait for it.
    turns: Mutex<HashMap<PathBuf, Weak<tokio::sync::Mutex<()>>>>,
    added: AtomicU64,
    is_full: Notify,
    complaint: Once,
}

impl Cache {
    pub fn new(folder: Option<PathBuf>) -> Self {
        Self(folder.map(|folder| {
            Arc::new(Disk {
                folder,
                turns: Mutex::default(),
                added: AtomicU64::new(0),
                is_full: Notify::new(),
                complaint: Once::new(),
            })
        }))
    }

    /// The cover with this name, from `download` unless it is known.
    pub async fn cover(
        &self,
        cover: &str,
        download: impl Future<Output = Result<Vec<u8>, EngineError>>,
    ) -> Result<Vec<u8>, EngineError> {
        let Some(disk) = &self.0 else {
            return download.await;
        };
        let path = disk.folder.join("covers").join(name(cover.as_bytes()));
        let turn = disk.turn(&path).lock_owned().await;
        let known = {
            let (disk, path) = (disk.clone(), path.clone());
            spawn_blocking(move || disk.read(&path, COVERS)).await
        };
        if let Some(picture) = known.ok().flatten().filter(|known| kind(known).is_some()) {
            return Ok(picture);
        }
        let picture = download.await?;
        if kind(&picture).is_some() {
            let (disk, picture) = (disk.clone(), picture.clone());
            // Nobody has to wait for the disk to see it.
            spawn_blocking(move || {
                disk.keep(&path, |path| replace(path, &picture));
                drop(turn);
            });
        }
        Ok(picture)
    }

    /// What Spotify answered `profile` not long ago.
    pub async fn list(&self, profile: &ProfileId, query: &Query) -> Option<Answer> {
        let disk = self.0.clone()?;
        let path = disk.list_path(profile, query)?;
        let read = spawn_blocking(move || disk.read(&path, LISTS));
        serde_json::from_slice(&read.await.ok()??).ok()
    }

    pub fn keep_list(&self, profile: &ProfileId, query: &Query, answer: &Answer) {
        if let Some(disk) = &self.0
            && let Some(path) = disk.list_path(profile, query)
        {
            // Others wait for the lock around this, so it does not wait for the disk. What a crash
            // damages is asked for again.
            disk.keep(&path, |path| {
                put(path, &serde_json::to_vec(answer)?).map(drop)
            });
        }
    }

    /// Deletes the lists of `profile`.
    pub fn forget(&self, profile: &ProfileId) {
        let Some(disk) = &self.0 else { return };
        match fs::remove_dir_all(disk.lists_of(profile)) {
            Err(error) if error.kind() != ErrorKind::NotFound => {
                tracing::error!(error = &error as &dyn std::error::Error, %profile, "cannot delete old lists");
            }
            _ => {}
        }
    }

    /// Deletes what is too old or too much, now and then.
    pub async fn tidy(self) {
        let Some(disk) = self.0 else { return };
        loop {
            let sweeping = disk.clone();
            let _ = spawn_blocking(move || sweeping.sweep()).await;
            let _ = tokio::time::timeout(DAY, disk.is_full.notified()).await;
        }
    }
}

impl Disk {
    fn lists_of(&self, profile: &ProfileId) -> PathBuf {
        self.folder.join("lists").join(profile.as_str())
    }

    fn list_path(&self, profile: &ProfileId, query: &Query) -> Option<PathBuf> {
        let query = serde_json::to_vec(query).ok()?;
        Some(self.lists_of(profile).join(name(&query)))
    }

    fn turn(&self, path: &Path) -> Arc<tokio::sync::Mutex<()>> {
        let mut turns = lock(&self.turns);
        if let Some(turn) = turns.get(path).and_then(Weak::upgrade) {
            return turn;
        }
        turns.retain(|_, turn| turn.strong_count() > 0);
        let turn = Arc::default();
        turns.insert(path.to_owned(), Arc::downgrade(&turn));
        turn
    }

    fn read(&self, path: &Path, limits: Limits) -> Option<Vec<u8>> {
        match read(path, limits.age) {
            Ok(content) => content,
            Err(error) => {
                self.complain(&error);
                None
            }
        }
    }

    fn keep(&self, path: &Path, write: impl FnOnce(&Path) -> io::Result<()>) {
        let kept = path.parent().map_or(Ok(()), |folder| {
            DirBuilder::new().recursive(true).mode(0o700).create(folder)
        });
        let length = kept
            .and_then(|()| write(path))
            .and_then(|()| path.metadata());
        match length {
            Ok(file) => {
                let added = self.added.fetch_add(file.len(), Ordering::Relaxed) + file.len();
                if added >= ADDED {
                    self.is_full.notify_one();
                }
            }
            Err(error) => self.complain(&error),
        }
    }

    fn sweep(&self) {
        self.added.store(0, Ordering::Relaxed);
        let lists = self.folder.join("lists");
        let people = entries(&lists).unwrap_or_default();
        let people = people.iter().map(|person| (person.path(), LISTS));
        for (folder, limits) in people.chain([(self.folder.join("covers"), COVERS)]) {
            if let Err(error) = sweep(&folder, limits) {
                self.complain(&error);
            }
        }
    }

    /// Only once: the next cover has the same trouble.
    fn complain(&self, error: &io::Error) {
        self.complaint.call_once(|| {
            let folder = self.folder.display();
            let error = error as &dyn std::error::Error;
            tracing::warn!(error, %folder, "cannot keep covers and lists");
        });
    }
}

/// Does not tell what somebody listens to, and fits every file system.
fn name(of: &[u8]) -> String {
    use std::fmt::Write as _;
    let digest = Sha256::digest(of);
    digest.iter().fold(String::new(), |mut name, byte| {
        let _ = write!(name, "{byte:02x}");
        name
    })
}

/// Clocks are set back a little now and then. What comes from further in the future was written while
/// the clock was wrong.
fn since(time: SystemTime) -> Duration {
    time.elapsed().unwrap_or_else(|error| {
        if error.duration() < DAY {
            Duration::ZERO
        } else {
            Duration::MAX
        }
    })
}

/// The content of the file at `path`, unless it is older than `age`. Notes that it was used.
fn read(path: &Path, age: Duration) -> io::Result<Option<Vec<u8>>> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let about = file.metadata()?;
    if since(about.modified()?) > age {
        return Ok(None);
    }
    let mut content = Vec::new();
    file.read_to_end(&mut content)?;
    if since(about.accessed()?) > DAY {
        // Without it, the file only goes earlier.
        let _ = note_use(&file);
    }
    Ok(Some(content))
}

/// Not every system does this by itself.
fn note_use(file: &File) -> io::Result<()> {
    file.set_times(FileTimes::new().set_accessed(SystemTime::now()))
}

fn entries(folder: &Path) -> io::Result<Vec<fs::DirEntry>> {
    match fs::read_dir(folder) {
        Ok(entries) => entries.collect(),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

/// Deletes the files in `folder` that are over the `limits`, and then the longest unused ones.
fn sweep(folder: &Path, limits: Limits) -> io::Result<()> {
    let mut kept = Vec::new();
    for entry in entries(folder)? {
        // Otherwise it is gone already, such as after logging out.
        let Ok(about) = entry.metadata() else {
            continue;
        };
        if !about.is_file() {
            continue;
        }
        let unused = since(about.accessed()?);
        if since(about.modified()?) > limits.age || unused > limits.unused {
            remove(&entry.path())?;
        } else {
            kept.push((unused, about.len(), entry.path()));
        }
    }
    kept.sort_unstable();
    let mut bytes = 0_u64;
    for (_, length, path) in kept {
        bytes = bytes.saturating_add(length);
        if bytes > limits.bytes {
            remove(&path)?;
        }
    }
    Ok(())
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;
    use std::sync::atomic::AtomicUsize;

    use super::*;

    const URL: &str = "https://i.scdn.co/image/a";
    const PICTURE: &[u8] = b"\xff\xd8\xff a cover";

    /// Counts the downloads.
    #[derive(Default)]
    struct Web(AtomicUsize);

    impl Web {
        async fn download(&self, content: &[u8]) -> Result<Vec<u8>, EngineError> {
            tokio::time::sleep(Duration::from_millis(20)).await;
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(content.to_vec())
        }

        fn count(&self) -> usize {
            self.0.load(Ordering::Relaxed)
        }
    }

    fn add(folder: &Path, name: &str, length: usize, age: Duration, unused: Duration) {
        let path = folder.join(name);
        fs::write(&path, vec![0; length]).unwrap();
        let now = SystemTime::now();
        let times = FileTimes::new()
            .set_modified(now - age)
            .set_accessed(now - unused);
        File::open(&path).unwrap().set_times(times).unwrap();
    }

    fn names(folder: &Path) -> Vec<String> {
        let entries = entries(folder).unwrap().into_iter();
        let mut names: Vec<_> = entries
            .map(|entry| entry.file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[tokio::test]
    async fn a_cover_is_downloaded_once() {
        let folder = tempfile::tempdir().unwrap();
        let (web, root) = (Web::default(), folder.path().join("cache"));
        let cache = Cache::new(Some(root.clone()));
        let get = || cache.cover(URL, web.download(PICTURE));
        let (one, other) = tokio::join!(get(), get());
        assert_eq!((&*one.unwrap(), &*other.unwrap()), (PICTURE, PICTURE));
        let again = Cache::new(Some(root.clone()));
        let picture = again.cover(URL, web.download(PICTURE)).await.unwrap();
        assert_eq!((&*picture, web.count()), (PICTURE, 1));
        let mode = |path: &Path| path.metadata().unwrap().permissions().mode() & 0o777;
        let path = root.join("covers").join(name(URL.as_bytes()));
        assert_eq!((mode(&root), mode(&path)), (0o700, 0o600));
        fs::write(&path, "damaged").unwrap();
        get().await.unwrap();
        assert_eq!(web.count(), 2);
    }

    #[tokio::test]
    async fn only_pictures_are_kept() {
        let folder = tempfile::tempdir().unwrap();
        let (web, cache) = (Web::default(), Cache::new(Some(folder.path().into())));
        for count in 1..=2 {
            let page = cache.cover(URL, web.download(b"<html>")).await.unwrap();
            assert_eq!((&*page, web.count()), (&b"<html>"[..], count));
        }
        assert!(names(folder.path()).is_empty());
    }

    #[tokio::test]
    async fn covers_show_up_without_a_place_to_keep_them() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("file");
        fs::write(&file, "").unwrap();
        for place in [None, Some(file)] {
            let (web, cache) = (Web::default(), Cache::new(place));
            for _ in 0..2 {
                let picture = cache.cover(URL, web.download(PICTURE)).await.unwrap();
                assert_eq!(picture, PICTURE);
            }
            assert_eq!(web.count(), 2);
        }
    }

    #[tokio::test]
    async fn a_list_is_kept_for_half_a_day() {
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::new(Some(folder.path().into()));
        let (sam, answer) = ("sam".parse().unwrap(), Answer::Saved(vec![true]));
        cache.keep_list(&sam, &Query::TopArtists, &answer);
        let known = cache.list(&sam, &Query::TopArtists).await;
        assert_eq!(known, Some(answer));
        assert_eq!(cache.list(&sam, &Query::RecentTracks).await, None);
        let disk = cache.0.as_ref().unwrap();
        let path = disk.list_path(&sam, &Query::TopArtists).unwrap();
        let old = SystemTime::now() - LISTS.age - Duration::from_secs(1);
        let times = FileTimes::new().set_modified(old);
        File::open(&path).unwrap().set_times(times).unwrap();
        assert_eq!(cache.list(&sam, &Query::TopArtists).await, None);
        disk.sweep();
        assert!(!path.exists());
        fs::write(&path, "{").unwrap();
        assert_eq!(cache.list(&sam, &Query::TopArtists).await, None);
    }

    #[test]
    fn using_a_file_does_not_make_it_younger() {
        let folder = tempfile::tempdir().unwrap();
        add(folder.path(), "a", 1, 9 * DAY, 8 * DAY);
        let path = folder.path().join("a");
        // Reading it would have the system note it.
        note_use(&File::open(&path).unwrap()).unwrap();
        let about = path.metadata().unwrap();
        assert!(since(about.accessed().unwrap()) < DAY);
        assert!(since(about.modified().unwrap()) > 8 * DAY);
        assert!(read(&path, 10 * DAY).unwrap().is_some());
        assert!(read(&path, 8 * DAY).unwrap().is_none());
    }

    #[test]
    fn a_clock_that_is_set_back_a_little_deletes_nothing() {
        let now = SystemTime::now();
        assert_eq!(since(now + DAY / 2), Duration::ZERO);
        assert_eq!(since(now + 2 * DAY), Duration::MAX);
    }

    #[test]
    fn what_is_old_or_unused_or_too_much_goes() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        add(folder, "old", 1, 11 * DAY, DAY);
        add(folder, "unused", 1, 9 * DAY, 6 * DAY);
        add(folder, "a", 40, 3 * DAY, DAY);
        add(folder, "b", 40, 2 * DAY, 2 * DAY);
        add(folder, "c", 40, 4 * DAY, 3 * DAY);
        fs::create_dir(folder.join("folder")).unwrap();
        let limits = Limits {
            age: 10 * DAY,
            unused: 5 * DAY,
            bytes: 100,
        };
        sweep(folder, limits).unwrap();
        assert_eq!(names(folder), ["a", "b", "folder"]);
        sweep(&folder.join("nowhere"), limits).unwrap();
    }

    #[tokio::test]
    async fn much_new_is_followed_by_a_sweep() {
        let folder = tempfile::tempdir().unwrap();
        let cache = Cache::new(Some(folder.path().into()));
        let disk = cache.0.clone().unwrap();
        let covers = folder.path().join("covers");
        fs::create_dir(&covers).unwrap();
        let tidy = tokio::spawn(cache.tidy());
        add(&covers, "first", 1, 200 * DAY, DAY);
        let gone = async |name: &str| {
            while covers.join(name).exists() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let patience = Duration::from_secs(5);
        disk.is_full.notify_one();
        tokio::time::timeout(patience, gone("first")).await.unwrap();
        add(&covers, "old", 1, 200 * DAY, DAY);
        let much = vec![0; usize::try_from(ADDED).unwrap()];
        disk.keep(&covers.join("new"), |path| fs::write(path, &much));
        tokio::time::timeout(patience, gone("old")).await.unwrap();
        assert_eq!(names(&covers), ["new"]);
        tidy.abort();
    }
}
