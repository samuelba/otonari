//! What whoever runs the server decides. Everything can be set in the environment.

use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::str::FromStr;

use anyhow::{Context as _, bail, ensure};
use clap::{ArgAction, Parser};
use otonari_engine::SonosSettings;
use url::{Host, Url};

/// Where every Sonos speaker answers.
const SONOS_PORT: u16 = 1400;

/// Otonari's server and web app.
///
/// The password comes from the environment only: `OTONARI_PASSWORD`, or a file named by
/// `OTONARI_PASSWORD_FILE`. It is the password itself or its Argon2id hash.
#[derive(Debug, Parser)]
#[command(version)]
pub struct Options {
    /// Where to listen
    #[arg(long, env = "OTONARI_LISTEN", default_value = "127.0.0.1:4700")]
    pub listen: SocketAddr,
    /// The address people open in their browser
    #[arg(
        long,
        env = "OTONARI_PUBLIC_URL",
        default_value = "http://127.0.0.1:4700"
    )]
    pub public_url: Public,
    /// Where settings and logins are kept
    #[arg(long, env = "OTONARI_DATA", default_value = "data")]
    pub data: PathBuf,
    /// The folder with the web app
    #[arg(long, env = "OTONARI_WEB", default_value = "web")]
    pub web: PathBuf,
    /// Believe X-Forwarded-For. Only behind a proxy that sets it, or people can pretend to be others
    #[arg(long, env = "OTONARI_TRUST_PROXY", action = ArgAction::Set, default_value_t = false)]
    pub trust_proxy: bool,
    /// The IP addresses of one or more speakers, where they cannot be found by themselves
    #[arg(long, env = "OTONARI_SONOS_HOST", value_delimiter = ',')]
    pub sonos_host: Vec<Speaker>,
    /// The port speakers report changes to
    #[arg(long, env = "OTONARI_EVENT_PORT")]
    pub event_port: Option<u16>,
    /// The IP address and port speakers reach that port at, if it differs, such as with Docker
    #[arg(long, env = "OTONARI_EVENT_ADDRESS")]
    pub event_address: Option<SocketAddr>,
    /// Ask the server that already runs whether it is well, and exit
    #[arg(long)]
    pub health: bool,
}

impl Options {
    /// Where the speakers are. `None` leaves it to the settings.
    pub fn network(&self) -> Option<SonosSettings> {
        let speakers: Vec<_> = self.sonos_host.iter().map(|one| one.0).collect();
        let is_set =
            !speakers.is_empty() || self.event_port.is_some() || self.event_address.is_some();
        is_set.then(|| SonosSettings {
            speakers,
            event_port: self.event_port.unwrap_or_default(),
            event_address: self.event_address,
        })
    }
}

/// `192.0.2.7` or `192.0.2.7:1400`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Speaker(SocketAddr);

impl FromStr for Speaker {
    type Err = std::net::AddrParseError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let text = text.trim();
        let address = text.parse::<IpAddr>();
        let address = address.map(|address| SocketAddr::new(address, SONOS_PORT));
        address.or_else(|_| text.parse()).map(Self)
    }
}

/// The address of the web app, as the browser sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Public {
    url: Url,
}

impl FromStr for Public {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let url = Url::parse(text).context("not an address such as https://otonari.example.com")?;
        ensure!(
            matches!(url.scheme(), "http" | "https"),
            "the address has to start with http or https"
        );
        ensure!(
            url.path() == "/" && url.query().is_none() && url.fragment().is_none(),
            "Otonari needs an address of its own, without a path"
        );
        ensure!(
            url.username().is_empty() && url.password().is_none(),
            "the address must not have a login in it"
        );
        Ok(Self { url })
    }
}

impl Public {
    pub fn is_secure(&self) -> bool {
        self.url.scheme() == "https"
    }

    /// As browsers write it into `Origin`.
    pub fn origin(&self) -> String {
        self.url.origin().ascii_serialization()
    }

    /// As browsers write it into `Host`.
    pub fn host(&self) -> &str {
        &self.url[url::Position::BeforeHost..url::Position::AfterPort]
    }

    /// Where Spotify sends the browser back to.
    pub fn redirect(&self) -> String {
        format!("{}/auth/spotify/callback", self.origin())
    }

    /// Spotify only accepts HTTPS and the IP address of this very computer.
    pub fn can_log_in(&self) -> bool {
        let is_here = match self.url.host() {
            Some(Host::Ipv4(address)) => address.is_loopback(),
            Some(Host::Ipv6(address)) => address.is_loopback(),
            _ => false,
        };
        self.is_secure() || is_here
    }
}

/// The password from `OTONARI_PASSWORD` or the file `OTONARI_PASSWORD_FILE` names.
pub fn password(get: impl Fn(&str) -> Option<String>) -> anyhow::Result<String> {
    let get = |name| get(name).filter(|value| !value.is_empty());
    match (get("OTONARI_PASSWORD"), get("OTONARI_PASSWORD_FILE")) {
        (Some(_), Some(_)) => bail!("set only one of OTONARI_PASSWORD and OTONARI_PASSWORD_FILE"),
        (Some(password), None) => Ok(password),
        (None, Some(path)) => {
            let text = std::fs::read_to_string(&path);
            let text = text.with_context(|| format!("cannot read the password from {path}"))?;
            Ok(text.trim_end_matches(['\r', '\n']).to_owned())
        }
        (None, None) => bail!(
            "Otonari does not start without a password: set OTONARI_PASSWORD or OTONARI_PASSWORD_FILE"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_public_address_is_split_as_browsers_do_it() {
        for (text, host, can_log_in) in [
            ("https://otonari.example.com", "otonari.example.com", true),
            (
                "https://otonari.example.com:443/",
                "otonari.example.com",
                true,
            ),
            ("http://127.0.0.1:4700", "127.0.0.1:4700", true),
            ("http://[::1]:4700", "[::1]:4700", true),
            ("http://nas.lan:4700", "nas.lan:4700", false),
            ("http://localhost:4700", "localhost:4700", false),
        ] {
            let public: Public = text.parse().unwrap();
            assert_eq!(public.host(), host);
            assert!(public.origin().ends_with(host) && !public.origin().ends_with('/'));
            assert_eq!(public.can_log_in(), can_log_in, "{text}");
        }
        for text in [
            "otonari.example.com",
            "ftp://example.com",
            "https://example.com/music",
            "https://me:secret@example.com",
        ] {
            assert!(text.parse::<Public>().is_err(), "{text}");
        }
    }

    #[test]
    fn speakers_need_no_port() {
        let options = |arguments: &[&str]| {
            Options::try_parse_from([&["otonari-server"], arguments].concat()).unwrap()
        };
        let set = options(&["--sonos-host", "192.0.2.7, 192.0.2.8:1401"]).network();
        let expected = ["192.0.2.7:1400", "192.0.2.8:1401"].map(|one| one.parse().unwrap());
        assert_eq!(set.unwrap().speakers, expected);
        assert_eq!(options(&[]).network(), None);
        let set = options(&["--event-port", "4701"]).network().unwrap();
        assert_eq!(set.event_port, 4701);
    }

    #[test]
    fn there_is_always_a_password() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("password");
        std::fs::write(&path, "from a file\n").unwrap();
        let path = path.to_str().unwrap();
        let read = |plain: &str, file: &str| {
            password(|name| match name {
                "OTONARI_PASSWORD" => Some(plain.to_owned()),
                _ => Some(file.to_owned()),
            })
        };
        assert_eq!(read("plain", "").unwrap(), "plain");
        assert_eq!(read("", path).unwrap(), "from a file");
        assert!(read("plain", path).is_err());
        assert!(read("", "").is_err());
        assert!(read("", "/does/not/exist").is_err());
    }
}
