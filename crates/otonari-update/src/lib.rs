//! Finds a newer release of Otonari on GitHub, and installs it over one that `install.sh` made.

mod error;
mod origin;
mod sums;

use std::process::{Command, ExitStatus, Stdio};
use std::time::Duration;

use reqwest::Client;
use serde::Deserialize;
use tokio::io::AsyncWriteExt as _;

pub use error::UpdateError;
pub use origin::Origin;
pub use semver::Version;
use sums::Sums;

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
const LATEST: &str = "https://api.github.com/repos/samuelba/otonari/releases/latest";
const RELEASE_KEY: &str = include_str!("../../../packaging/minisign.pub");
const INSTALLER: &str = "install.sh";
const PATIENCE: Duration = Duration::from_secs(30);
/// The installer and the checksums are a few kilobytes. The installer gets the rest itself.
const MOST: usize = 1024 * 1024;

/// A release that is newer than this Otonari.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    /// The page that says what is new.
    pub page: String,
}

#[derive(Debug, Deserialize)]
struct Latest {
    tag_name: String,
    html_url: String,
}

/// Where releases come from, and whose signature they need.
#[derive(Debug)]
struct Source {
    client: Client,
    latest: String,
    files: String,
    key: &'static str,
}

/// The newest release, unless this is it.
pub async fn newer() -> Result<Option<Release>, UpdateError> {
    Source::github()?.newer(CURRENT).await
}

/// Installs `version` with its own installer. Nothing runs that the release key did not sign.
pub async fn install(version: &Version) -> Result<(), UpdateError> {
    let (script, command) = Source::github()?.installer(version).await?;
    run(&script, command).await
}

impl Source {
    fn github() -> Result<Self, UpdateError> {
        let client = Client::builder()
            .https_only(true)
            .timeout(PATIENCE)
            // GitHub refuses requests without a name.
            .user_agent(concat!("otonari/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Self {
            client,
            latest: LATEST.into(),
            files: format!("{REPOSITORY}/releases/download"),
            key: RELEASE_KEY,
        })
    }

    async fn newer(&self, current: &str) -> Result<Option<Release>, UpdateError> {
        let request = self.client.get(&self.latest);
        let response = request
            .header("accept", "application/vnd.github+json")
            .send()
            .await?;
        newer_than(current, response.error_for_status()?.json().await?)
    }

    /// The installer of `version`, and the command that reads it.
    async fn installer(&self, version: &Version) -> Result<(Vec<u8>, Command), UpdateError> {
        let bundle = bundle(version, std::env::consts::ARCH)?;
        let list = self.file(version, "SHA256SUMS").await?;
        let signature = self.file(version, "SHA256SUMS.minisig").await?;
        let sums = Sums::signed(self.key, &list, &signature, version)?;
        let script = self.file(version, INSTALLER).await?;
        sums.check(INSTALLER, &script)?;
        Ok((script, command(version, sums.of(&bundle)?)))
    }

    async fn file(&self, version: &Version, name: &str) -> Result<Vec<u8>, UpdateError> {
        let url = format!("{}/v{version}/{name}", self.files);
        let response = self.client.get(url).send().await?;
        let mut response = response.error_for_status()?;
        let mut content = Vec::new();
        while let Some(part) = response.chunk().await? {
            if content.len() + part.len() > MOST {
                return Err(UpdateError::TooLarge(name.into()));
            }
            content.extend_from_slice(&part);
        }
        Ok(content)
    }
}

fn newer_than(current: &str, latest: Latest) -> Result<Option<Release>, UpdateError> {
    let odd = || UpdateError::Unexpected(latest.tag_name.clone());
    let tag = latest.tag_name.strip_prefix('v').ok_or_else(odd)?;
    let version = Version::parse(tag).map_err(|_| odd())?;
    // It is opened in the browser.
    if !latest.html_url.starts_with(&format!("{REPOSITORY}/")) {
        return Err(UpdateError::Unexpected(latest.html_url));
    }
    let is_newer = Version::parse(current).is_ok_and(|current| version > current);
    Ok(is_newer.then_some(Release {
        version,
        page: latest.html_url,
    }))
}

fn bundle(version: &Version, arch: &str) -> Result<String, UpdateError> {
    match arch {
        "x86_64" | "aarch64" => Ok(format!("otonari-{version}-{arch}-linux.tar.gz")),
        _ => Err(UpdateError::NoBuild(arch.into())),
    }
}

/// Runs a script from its input, so that it never lies in a folder where somebody could change it.
fn command(version: &Version, sum: &str) -> Command {
    let mut command = Command::new("sh");
    command
        .args(["-s", "--", "--force"])
        .env("OTONARI_VERSION", version.to_string())
        .env("OTONARI_SHA256", sum);
    command
}

async fn run(script: &[u8], command: Command) -> Result<(), UpdateError> {
    let cannot_run = |error: std::io::Error| UpdateError::Installer(error.to_string());
    let mut child = tokio::process::Command::from(command)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(cannot_run)?;
    if let Some(mut input) = child.stdin.take() {
        // An installer that stops early says why, which is worth more than this error.
        let _ = input.write_all(script).await;
    }
    let output = child.wait_with_output().await.map_err(cannot_run)?;
    let said = String::from_utf8_lossy(&output.stderr);
    tracing::info!(status = %output.status, %said, "the installer ended");
    if output.status.success() {
        Ok(())
    } else {
        Err(UpdateError::Installer(reason(&said, output.status)))
    }
}

/// What the installer said last.
fn reason(said: &str, status: ExitStatus) -> String {
    let last = said.lines().map(str::trim).rfind(|line| !line.is_empty());
    last.map_or_else(
        || format!("the installer stopped ({status})"),
        |line| {
            let words = line.strip_prefix("otonari install: ").unwrap_or(line);
            words.to_owned()
        },
    )
}

#[cfg(test)]
mod tests;
