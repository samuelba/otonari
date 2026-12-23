use otonari_core::{InvalidCommand, OutputId, ProfileId};
use otonari_sonos::SpeakerError;
use otonari_spotify::SpotifyError;

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("there is no output {0} right now")]
    UnknownOutput(OutputId),
    #[error("there is no profile {0}")]
    UnknownProfile(ProfileId),
    #[error("choose whose Spotify account to play from")]
    NoProfile,
    #[error("{0} has no Spotify account linked in Sonos")]
    NotInSonos(String),
    #[error("{0} is not logged in to Spotify")]
    NotLoggedIn(String),
    #[error("enter the client ID of your Spotify app first")]
    NoClientId,
    #[error("this is the Spotify account of {0}, choose another one")]
    SameAccount(String),
    #[error("{0} is louder than allowed and cannot be turned down")]
    TooLoud(String),
    #[error("the picture cannot be loaded")]
    NoPicture,
    #[error("{0}")]
    Unsupported(&'static str),
    #[error("there is nothing to play in it")]
    Empty,
    #[error(transparent)]
    Command(#[from] InvalidCommand),
    #[error(transparent)]
    Sonos(#[from] SpeakerError),
    #[error(transparent)]
    Spotify(#[from] SpotifyError),
    #[error("cannot use the settings: {0}")]
    Store(#[from] std::io::Error),
}
