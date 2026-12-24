//! Talks to the Spotify Web API for one account at a time. Knows nothing about Sonos: rooms play
//! through the account linked there, not through this login.

pub mod auth;
pub mod client;
mod discover;
pub mod error;
mod library;
mod player;
pub mod quota;
mod station;
mod wire;

pub use auth::{ClientId, Endpoints, InvalidClientId, Login, Tokens};
pub use client::Spotify;
pub use discover::Moody;
pub use error::SpotifyError;
pub use library::Account;
pub use player::Start;
pub use quota::Quota;
