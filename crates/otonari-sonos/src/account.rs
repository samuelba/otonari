//! A Spotify account linked in the Sonos household. Stays in the engine: clients only learn whether
//! a profile has one.

use std::fmt;

use serde::{Deserialize, Serialize};

const MAX_LENGTH: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("not a Sonos account token")]
pub struct InvalidToken;

/// Chooses the account when something is queued. `0` is the household's default account.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Token(String);

impl Token {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Token {
    type Error = InvalidToken;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let valid = (1..=MAX_LENGTH).contains(&text.len())
            && text.bytes().all(|byte| byte.is_ascii_alphanumeric());
        if valid {
            Ok(Self(text))
        } else {
            Err(InvalidToken)
        }
    }
}

impl From<Token> for String {
    fn from(token: Token) -> Self {
        token.0
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(…)")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Account {
    pub token: Token,
    /// The `sn` Sonos writes into the queue. It replaces a wrong one and plays from the default
    /// account when the token is unknown, so compare this after queueing.
    pub serial: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_token_never_reaches_a_speaker() {
        for text in ["", "a b", "x</desc>", "x&", &"a".repeat(65)] {
            assert_eq!(
                Token::try_from(text.to_owned()),
                Err(InvalidToken),
                "{text}"
            );
        }
        let json = r#"{"token":"<&","serial":1}"#;
        assert!(serde_json::from_str::<Account>(json).is_err());
    }

    #[test]
    fn logs_do_not_show_the_token() {
        let token = Token::try_from("0a1b2c3d".to_owned()).unwrap();
        assert!(!format!("{token:?}").contains("0a1b2c3d"));
        assert_eq!(serde_json::to_string(&token).unwrap(), "\"0a1b2c3d\"");
    }
}
