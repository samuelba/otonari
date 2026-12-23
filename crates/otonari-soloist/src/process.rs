//! Finds, starts and stops the program.

use std::env;
use std::fs;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use otonari_core::{DeviceId, LocalStage, Volume};
use rustix::process::{Pid, Signal, kill_process, test_kill_process};
use tokio::io::{AsyncBufReadExt as _, AsyncRead, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};

use crate::log::{self, Line};

const NAME: &str = "soloist";
/// How Soloist says that its version has ended.
const EXPIRED: i32 = 10;
const INTEGRATOR: &str = "--integrator-name";
const OTONARI: &str = "otonari";
const CHECK: Duration = Duration::from_millis(20);
const GOODBYE: Duration = Duration::from_secs(3);

/// Where Soloist keeps its key and its session unless told otherwise.
pub fn default_folder() -> Option<PathBuf> {
    let home = || env::home_dir().map(|home| home.join(".local/share"));
    let data = env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    let data = data.filter(|path| path.is_absolute()).or_else(home)?;
    Some(data.join(NAME))
}

/// The program in the usual places. Its installer uses `~/.local/bin`, which an app started from
/// the desktop may not have in its `PATH`.
pub fn find() -> Option<PathBuf> {
    let path = env::var_os("PATH").unwrap_or_default();
    let own = env::home_dir().map(|home| home.join(".local/bin"));
    let folders = env::split_paths(&path).chain(own);
    let mut programs = folders.map(|folder| folder.join(NAME));
    programs.find(|program| program.is_file())
}

/// Where a Soloist that already runs with this folder listens. It may have ended without tidying up.
pub fn running(folder: &Path) -> Option<SocketAddr> {
    let read = |name| fs::read_to_string(folder.join(name)).ok();
    let address: IpAddr = read("ws.addr")?.trim().parse().ok()?;
    let port = read("ws.port")?.trim().parse().ok()?;
    // Anybody who can reach it controls it, so it has no business elsewhere.
    address
        .is_loopback()
        .then(|| SocketAddr::new(address, port))
}

/// A Soloist that an Otonari started and left behind.
#[derive(Debug)]
pub struct Orphan(Pid);

pub fn orphan(folder: &Path) -> Option<Orphan> {
    let id = fs::read_to_string(folder.join("soloist.pid")).ok()?;
    let id: i32 = id.trim().parse().ok()?;
    let words = fs::read(format!("/proc/{id}/cmdline")).ok()?;
    let mut words = words.split(|byte| *byte == 0);
    // The ID may have gone to another program since.
    let is_ours =
        words.any(|word| word == INTEGRATOR.as_bytes()) && words.next() == Some(OTONARI.as_bytes());
    let status = fs::read_to_string(format!("/proc/{id}/status")).ok()?;
    let parent = status.lines().find_map(|line| line.strip_prefix("PPid:"))?;
    let parent = fs::read(format!("/proc/{}/comm", parent.trim())).ok();
    let is_kept = parent.is_some() && parent == fs::read("/proc/self/comm").ok();
    let pid = Pid::from_raw(id)?;
    (is_ours && !is_kept).then_some(Orphan(pid))
}

impl Orphan {
    pub async fn stop(self) {
        if kill_process(self.0, Signal::TERM).is_err() {
            return;
        }
        let ended = async {
            while test_kill_process(self.0).is_ok() {
                sleep(CHECK).await;
            }
        };
        if timeout(GOODBYE, ended).await.is_err() {
            tracing::warn!("a Soloist from before does not end");
        }
    }
}

/// What Spotify calls this computer. Known once it has run.
pub fn device(folder: &Path) -> Option<DeviceId> {
    let id = fs::read_to_string(folder.join(".device_id")).ok()?;
    id.trim().parse().ok()
}

/// Ends when this is dropped.
#[derive(Debug)]
pub struct Program {
    child: Child,
    lines: mpsc::Receiver<Line>,
    /// What it complained about.
    complaint: Option<LocalStage>,
    pub address: SocketAddr,
}

impl Program {
    pub fn start(program: &Path, folder: &Path, name: &str, volume: Volume) -> io::Result<Self> {
        // Not a fixed one: pages in a browser could guess it.
        let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let address = free.local_addr()?;
        drop(free);
        let mut child = Command::new(program)
            .args(["-n", name, INTEGRATOR, OTONARI, "--ws"])
            .arg(address.to_string())
            .args(["--initial-volume", &volume.percent().to_string()])
            .arg("-D")
            .arg(folder)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            // Ctrl+C in a terminal is for Otonari, which then says goodbye.
            .process_group(0)
            .kill_on_drop(true)
            .spawn()?;
        let (sender, lines) = mpsc::channel(64);
        if let Some(out) = child.stdout.take() {
            tokio::spawn(read(out, sender.clone()));
        }
        if let Some(out) = child.stderr.take() {
            tokio::spawn(read(out, sender));
        }
        Ok(Self {
            child,
            lines,
            complaint: None,
            address,
        })
    }

    pub fn has_ended(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }

    /// What it prints next. `None` once it prints no more.
    pub async fn line(&mut self) -> Option<Line> {
        let line = self.lines.recv().await?;
        match line {
            Line::NoKey => self.complaint = Some(LocalStage::NoKey),
            Line::Taken => self.complaint = Some(LocalStage::Taken),
            _ => {}
        }
        Some(line)
    }

    /// Why it ended, from what it printed and how.
    pub async fn reason(&mut self) -> LocalStage {
        let status = timeout(GOODBYE, self.child.wait()).await;
        // Something it started may keep its output open.
        while let Ok(Some(_)) = timeout(GOODBYE, self.line()).await {}
        match status {
            Ok(Ok(status)) if status.code() == Some(EXPIRED) => LocalStage::Expired,
            _ => self.complaint.unwrap_or(LocalStage::Failed),
        }
    }

    pub async fn stop(mut self) {
        let pid = self.child.id().and_then(|id| i32::try_from(id).ok());
        if let Some(pid) = pid.and_then(Pid::from_raw)
            && kill_process(pid, Signal::TERM).is_ok()
            && timeout(GOODBYE, self.child.wait()).await.is_ok()
        {
            return;
        }
        if let Err(error) = self.child.kill().await {
            let error = &error as &dyn std::error::Error;
            tracing::warn!(error, "cannot stop Soloist");
        }
    }
}

/// Reads to the end, also when nobody wants the lines any more: a full pipe would stop Soloist.
async fn read(out: impl AsyncRead + Unpin, lines: mpsc::Sender<Line>) {
    let mut out = BufReader::new(out).split(b'\n');
    while let Ok(Some(line)) = out.next_segment().await {
        let line = log::parse(&String::from_utf8_lossy(&line));
        if line != Line::Other {
            let _ = lines.send(line).await;
        }
    }
}
