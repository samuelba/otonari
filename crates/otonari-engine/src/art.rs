//! Fetches pictures, because browsers and other computers cannot always reach a speaker.

use otonari_sonos::transport::spotify_uri;
use reqwest::Url;

use crate::EngineError;
use crate::engine::{Engine, Shared};

const MAX_LENGTH: usize = 4 * 1024 * 1024;
const HOSTS: [&str; 2] = [".scdn.co", ".spotifycdn.com"];

impl Engine {
    /// The picture behind the `art_url` of an item. Only Spotify and the speakers are asked.
    pub async fn art(&self, url: &str) -> Result<Vec<u8>, EngineError> {
        let refused = || EngineError::Unsupported("this is not the address of a picture");
        let url = self.shared.art_url(url).ok_or_else(refused)?;
        let download = self.shared.download(url.clone());
        match lasting_name(&url) {
            Some(name) => self.shared.cache.cover(&name, download).await,
            None => download.await,
        }
    }
}

/// What to keep the picture behind a checked `url` as. `None` when it may change, such as for radio.
fn lasting_name(url: &Url) -> Option<String> {
    // Speakers have no HTTPS.
    if url.scheme() == "https" {
        return Some(url.to_string());
    }
    // A speaker needs a moment for each cover, every time. All of them have the same one for a song,
    // whoever's account it plays from.
    let (_, source) = url.query_pairs().find(|(key, _)| key == "u")?;
    let media = spotify_uri(&source)?;
    Some(format!("sonos {}", String::from(media)))
}

/// What the picture is, whatever its sender says. `None` when it is none.
pub fn kind(picture: &[u8]) -> Option<&'static str> {
    match picture {
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [b'G', b'I', b'F', b'8', ..] => Some("image/gif"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some("image/webp"),
        _ => None,
    }
}

impl Shared {
    async fn download(&self, url: Url) -> Result<Vec<u8>, EngineError> {
        let mut answer = self.pictures.get(url).send().await;
        let mut picture = Vec::new();
        loop {
            let response = answer.as_mut().map_err(|_| EngineError::NoPicture)?;
            if !response.status().is_success() {
                return Err(EngineError::NoPicture);
            }
            match response.chunk().await {
                Ok(Some(chunk)) if picture.len() + chunk.len() <= MAX_LENGTH => {
                    picture.extend(chunk);
                }
                Ok(None) => return Ok(picture),
                _ => return Err(EngineError::NoPicture),
            }
        }
    }

    fn art_url(&self, url: &str) -> Option<Url> {
        if url.starts_with("/getaa?") {
            let speaker = self.any_speaker()?;
            return Url::parse(&format!("http://{}{url}", speaker.address())).ok();
        }
        let url = Url::parse(url).ok()?;
        let speaker = url.path() == "/getaa" && self.is_speaker(&url);
        let spotify = url.scheme() == "https"
            && url.port().is_none()
            && url
                .host_str()
                .is_some_and(|host| HOSTS.iter().any(|known| host.ends_with(known)));
        (speaker || spotify).then_some(url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_song_has_one_cover_on_all_speakers() {
        let name = |address: &str, source: &str| {
            let url = format!("http://{address}:1400/getaa?s=1&u={source}");
            lasting_name(&Url::parse(&url).unwrap())
        };
        let song = |letter: &str, serial| {
            let id = letter.repeat(22);
            format!("x-sonos-spotify%3aspotify%253atrack%253a{id}%3fsid%3d9%26sn%3d{serial}")
        };
        let one = name("192.0.2.1", &song("a", 3));
        assert!(one.is_some());
        assert_eq!(one, name("192.0.2.2", &song("a", 6)));
        assert_ne!(one, name("192.0.2.1", &song("b", 3)));
        assert_eq!(name("192.0.2.1", "x-rincon-mp3radio%3a%2f%2fexample"), None);
    }

    #[test]
    fn pictures_are_told_from_others() {
        assert_eq!(kind(b"\xff\xd8\xff\xe0rest"), Some("image/jpeg"));
        assert_eq!(kind(b"RIFF1234WEBPrest"), Some("image/webp"));
        for other in [&b"<svg onload=alert(1)>"[..], b"<html>", b""] {
            assert_eq!(kind(other), None);
        }
    }
}
