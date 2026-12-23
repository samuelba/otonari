//! Controls Sonos speakers over their local UPnP API. See `docs/sonos.md` for how a Spotify account
//! is chosen.

pub mod account;
pub mod discovery;
pub mod enqueue;
pub mod events;
pub mod favorites;
pub mod monitor;
mod network;
pub mod rendering;
pub mod soap;
pub mod speaker;
pub mod topology;
pub mod transport;
mod watcher;
mod xml;

pub use account::{Account, Token};
pub use enqueue::Enqueue;
pub use network::Network;
pub use speaker::{Speaker, SpeakerError};
pub use xml::ParseError;
