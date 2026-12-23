//! The way in for an AI agent on this computer: a socket that only its owner can open.

use std::fs::{self, Permissions};
use std::io;
use std::os::unix::fs::{FileTypeExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

use otonari_engine::Engine;
use tokio::net::UnixListener;
use tokio::task::AbortHandle;

use crate::paths;

const PROGRAM: &str = "otonari";

/// Agents get in until this is dropped. That also ends their conversations.
#[derive(Debug)]
pub struct Door {
    path: PathBuf,
    task: AbortHandle,
}

impl Door {
    /// Only for whoever has locked `folder`: what is left from before is removed.
    pub fn open(engine: Engine, folder: &Path) -> io::Result<Self> {
        let path = paths::socket(folder);
        let old = fs::symlink_metadata(&path);
        if old.is_ok_and(|old| old.file_type().is_socket()) {
            fs::remove_file(&path)?;
        }
        let listener = UnixListener::bind(&path)?;
        fs::set_permissions(&path, Permissions::from_mode(0o600))?;
        let task = tokio::spawn(otonari_mcp::serve_socket(engine, listener));
        Ok(Self {
            path,
            task: task.abort_handle(),
        })
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        self.task.abort();
        let _ = fs::remove_file(&self.path);
    }
}

/// Connects the agent that started this program with the Otonari that is open.
pub fn relay(folder: &Path) -> anyhow::Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .build()?;
    let (input, output) = (tokio::io::stdin(), tokio::io::stdout());
    let done = runtime.block_on(otonari_mcp::relay(&paths::socket(folder), input, output));
    // Reading the input cannot be stopped, and would hold up the end.
    runtime.shutdown_background();
    match done.as_ref().map_err(io::Error::kind) {
        Err(io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused) => {
            anyhow::bail!("open Otonari and turn on “AI agent” in its settings first")
        }
        _ => Ok(done?),
    }
}

/// What connects Claude Code with the Otonari that uses `folder`.
pub fn command(folder: &Path) -> String {
    let program = std::env::current_exe().ok();
    let program = program.filter(|program| !is_found(program));
    let program = program.map_or_else(|| PROGRAM.to_owned(), |program| quote(&program));
    let other = paths::data().is_none_or(|usual| usual != folder);
    let folder = std::path::absolute(folder).unwrap_or_else(|_| folder.to_owned());
    let data = other.then(|| format!(" --data {}", quote(&folder)));
    let data = data.unwrap_or_default();
    format!("claude mcp add --scope user otonari -- {program} mcp{data}")
}

/// Whether a shell starts `program` by its name.
fn is_found(program: &Path) -> bool {
    let folders = std::env::var_os("PATH").unwrap_or_default();
    let first = std::env::split_paths(&folders).find_map(|at| at.join(PROGRAM).canonicalize().ok());
    first.is_some_and(|first| program.canonicalize().is_ok_and(|program| program == first))
}

fn quote(path: &Path) -> String {
    let text = path.to_string_lossy();
    let is_plain = |letter: char| letter.is_alphanumeric() || "/._-+".contains(letter);
    if text.chars().all(is_plain) {
        text.into_owned()
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    use otonari_engine::{Config, Store};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    use super::*;

    fn engine(folder: &Path) -> Engine {
        // With an address, nobody searches the network for speakers.
        let settings = r#"{"sonos": {"speakers": ["127.0.0.1:9"]}}"#;
        fs::write(folder.join("settings.json"), settings).unwrap();
        Engine::start(Config::new(Store::open(folder).unwrap())).unwrap()
    }

    #[tokio::test]
    async fn the_door_is_private_and_closes() {
        let folder = tempfile::tempdir().unwrap();
        let engine = engine(folder.path());
        let path = paths::socket(folder.path());
        // Left by an Otonari that was killed.
        drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
        let door = Door::open(engine, folder.path()).unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let mut agent = tokio::net::UnixStream::connect(&path).await.unwrap();
        let hello = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}"#;
        agent
            .write_all(format!("{hello}\n").as_bytes())
            .await
            .unwrap();
        let mut answer = [0; 512];
        let length = agent.read(&mut answer).await.unwrap();
        assert!(String::from_utf8_lossy(&answer[..length]).contains(r#""name":"otonari""#));
        drop(door);
        assert!(!path.exists());
        while agent.read(&mut answer).await.unwrap_or_default() > 0 {}
    }

    #[tokio::test]
    async fn a_file_that_is_no_socket_stays() {
        let folder = tempfile::tempdir().unwrap();
        let engine = engine(folder.path());
        let path = paths::socket(folder.path());
        fs::write(&path, "mine").unwrap();
        assert!(Door::open(engine, folder.path()).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "mine");
    }

    #[test]
    fn an_agent_is_told_what_to_do_when_otonari_is_closed() {
        let folder = tempfile::tempdir().unwrap();
        let error = relay(folder.path()).unwrap_err();
        assert!(error.to_string().contains("turn on “AI agent”"));
    }

    #[test]
    fn the_command_finds_this_very_otonari() {
        let command = command(Path::new("/home/sam's music"));
        let program = std::env::current_exe().unwrap();
        let program = program.display();
        let expected = format!(r"-- {program} mcp --data '/home/sam'\''s music'");
        assert!(command.ends_with(&expected), "{command}");
    }
}
