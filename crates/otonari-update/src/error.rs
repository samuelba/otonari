//! Why there is no update.

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("cannot reach GitHub")]
    Unreachable(#[source] reqwest::Error),
    #[error("GitHub refused ({0})")]
    Refused(u16),
    #[error("GitHub sent something unexpected: {0}")]
    Unexpected(String),
    #[error("the update is not signed by the maker of Otonari. Nothing was installed")]
    Unsigned,
    /// Somebody may pass an old release off as a new one.
    #[error("the update is signed as “{0}”, which is another one. Nothing was installed")]
    OtherRelease(String),
    #[error("{0} does not match its checksum. Nothing was installed")]
    Damaged(String),
    #[error("{0} is too large. Nothing was installed")]
    TooLarge(String),
    #[error("there is no Otonari for {0}")]
    NoBuild(String),
    /// In its own words.
    #[error("{0}")]
    Installer(String),
}

impl From<reqwest::Error> for UpdateError {
    fn from(error: reqwest::Error) -> Self {
        let error = error.without_url();
        if let Some(status) = error.status() {
            Self::Refused(status.as_u16())
        } else if error.is_decode() {
            Self::Unexpected(error.to_string())
        } else {
            Self::Unreachable(error)
        }
    }
}
