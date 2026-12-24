use crate::enqueue::EnqueueError;
use crate::soap::SoapError;
use crate::xml::ParseError;

#[derive(Debug, thiserror::Error)]
pub enum SpeakerError {
    #[error("{}", if .0.is_timeout() { "the speaker takes too long to answer" } else { "the speaker does not answer" })]
    Unreachable(#[from] reqwest::Error),
    #[error(transparent)]
    Soap(#[from] SoapError),
    #[error(transparent)]
    Enqueue(#[from] EnqueueError),
    #[error("Sonos chose another Spotify account (sn={actual:?} instead of {expected})")]
    WrongAccount { expected: u32, actual: Option<u32> },
    #[error("the speaker's answer is too long")]
    TooLong,
    #[error("the queue was changed by someone else at the same time")]
    QueueChanged,
    #[error("this song is not in the list any more")]
    NotInList,
    #[error("the queue has no more songs in this direction")]
    EndOfQueue,
    #[error("Sonos cannot get {0} from Spotify")]
    NotOnSpotify(String),
}

impl From<ParseError> for SpeakerError {
    fn from(error: ParseError) -> Self {
        Self::Soap(error.into())
    }
}
