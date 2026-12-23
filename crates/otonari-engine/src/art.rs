//! Fetches pictures, because browsers and other computers cannot always reach a speaker.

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
        let mut answer = self.shared.pictures.get(url).send().await;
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
}

impl Shared {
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
