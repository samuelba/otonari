//! Lets an AI agent choose the music. Everything goes through the engine, so an agent is held to
//! the same accounts and volume limits as everybody else.

mod dj;
mod effect;
mod names;
mod socket;
mod wire;

use std::sync::Arc;

use otonari_engine::Engine;
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};

pub use dj::Dj;
pub use socket::{relay, serve_socket};

/// More than 200 songs need.
const LONGEST_BODY: usize = 256 * 1024;

/// Answers agents over HTTP. Whoever mounts it has to check who asks.
pub fn http(engine: Engine) -> StreamableHttpService<Dj, NeverSessionManager> {
    let dj = Dj::new(engine);
    // Without sessions, a key that was taken back is worth nothing from the next request on.
    let mut config = StreamableHttpServerConfig::default().disable_allowed_hosts();
    config.legacy_session_mode = false;
    config.json_response = true;
    config.max_request_body_bytes = LONGEST_BODY;
    StreamableHttpService::new(
        move || Ok(dj.clone()),
        Arc::new(NeverSessionManager::default()),
        config,
    )
}
