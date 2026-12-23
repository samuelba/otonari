//! The HTTP client for speakers. Anything in the network can claim to be one, so it follows no
//! redirects, which would hand account tokens to another host, and limits what it reads.

use reqwest::{RequestBuilder, Response, redirect::Policy};

/// A full page of the queue or the favorites is well below 1 MB.
const MAX_BODY: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct Network(reqwest::Client);

impl Network {
    pub fn new() -> Result<Self, reqwest::Error> {
        let client = reqwest::Client::builder()
            .redirect(Policy::none())
            .build()?;
        Ok(Self(client))
    }

    pub(crate) fn request(&self, method: reqwest::Method, url: &str) -> RequestBuilder {
        self.0.request(method, url)
    }
}

/// The text of `answer`, or `None` when it is too long.
pub(crate) async fn read(mut answer: Response) -> Result<Option<String>, reqwest::Error> {
    let mut body = Vec::new();
    while let Some(chunk) = answer.chunk().await? {
        if body.len() + chunk.len() > MAX_BODY {
            return Ok(None);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(Some(String::from_utf8_lossy(&body).into_owned()))
}
