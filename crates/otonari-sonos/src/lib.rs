//! Controls Sonos speakers over their local UPnP API. See `docs/sonos.md` for how a Spotify account
//! is chosen.

pub mod account;
pub mod enqueue;
pub mod rendering;
pub mod soap;
pub mod topology;
pub mod transport;
mod xml;

pub use account::{Account, Token};
pub use enqueue::Enqueue;
pub use xml::ParseError;
