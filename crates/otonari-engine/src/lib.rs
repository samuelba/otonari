//! Knows the whole household. The desktop app, the server and the DJ all talk to an [`Engine`], so
//! that rules such as volume limits hold for everybody.

mod art;
mod browse;
mod connect;
pub mod engine;
pub mod error;
mod limit;
mod local;
mod logins;
mod pace;
mod play;
pub mod settings;
mod setup;
mod sonos;
mod start;
pub mod store;

pub use engine::{Config, Engine};
pub use error::EngineError;
pub use otonari_soloist as soloist;
pub use pace::Pace;
pub use settings::{Person, Settings};
pub use setup::SonosAccount;
pub use store::Store;
