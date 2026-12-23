//! The one password of the household.

use argon2::Argon2;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher as _, PasswordVerifier as _};

const SHORTEST: usize = 8;
const HASHED: &str = "$argon2id$";
/// What Docker Compose leaves of a hash when its `$` are not doubled.
const TORN: &str = "=19=";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InvalidPassword {
    #[error("the password needs at least {SHORTEST} characters")]
    TooShort,
    #[error("the password starts like an Argon2 hash, but is not one: {0}")]
    BadHash(String),
    #[error("the password is a damaged Argon2 hash: in an .env file, write every $ as $$")]
    TornHash,
}

/// Only the hash is kept, so that the password shows up nowhere.
#[derive(Clone, PartialEq, Eq)]
pub struct Password(String);

impl std::fmt::Debug for Password {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Password")
    }
}

impl Password {
    /// `text` is the password or its Argon2id hash. `known` is the hash used last time: it is kept
    /// while it still fits, so that nobody has to log in again after a restart.
    pub fn new(text: &str, known: Option<&str>) -> Result<Self, InvalidPassword> {
        if text.starts_with(HASHED) {
            let bad = |error: argon2::password_hash::phc::Error| {
                InvalidPassword::BadHash(error.to_string())
            };
            PasswordHash::new(text).map_err(bad)?;
            return Ok(Self(text.to_owned()));
        }
        if text.starts_with(TORN) {
            return Err(InvalidPassword::TornHash);
        }
        if text.chars().count() < SHORTEST {
            return Err(InvalidPassword::TooShort);
        }
        if let Some(known) = known.map(|known| Self(known.to_owned()))
            && known.is(text)
        {
            return Ok(known);
        }
        let hash = Argon2::default().hash_password(text.as_bytes());
        let hash = hash.expect("the default parameters are valid");
        Ok(Self(hash.to_string()))
    }

    pub fn as_hash(&self) -> &str {
        &self.0
    }

    /// Takes tens of milliseconds and 19 MiB on purpose.
    pub fn is(&self, text: &str) -> bool {
        PasswordHash::new(&self.0).is_ok_and(|hash| {
            Argon2::default()
                .verify_password(text.as_bytes(), &hash)
                .is_ok()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_or_its_hash_works() {
        let plain = Password::new("correct horse", None).unwrap();
        assert!(plain.is("correct horse") && !plain.is("wrong horse"));
        assert!(!format!("{plain:?}").contains("argon2"));
        let hashed = Password::new(plain.as_hash(), None).unwrap();
        assert!(hashed.is("correct horse") && !hashed.is(plain.as_hash()));
    }

    #[test]
    fn a_hash_is_kept_only_while_it_fits() {
        let first = Password::new("correct horse", None).unwrap();
        let again = Password::new("correct horse", Some(first.as_hash())).unwrap();
        assert_eq!(first, again);
        let changed = Password::new("another horse", Some(first.as_hash())).unwrap();
        assert_ne!(first, changed);
        assert!(Password::new("correct horse", Some("damaged")).is_ok());
    }

    #[test]
    fn weak_and_broken_passwords_are_refused() {
        assert_eq!(Password::new("short", None), Err(InvalidPassword::TooShort));
        let broken = Password::new("$argon2id$oops", None);
        assert!(matches!(broken, Err(InvalidPassword::BadHash(_))));
        let torn = Password::new("=19=19456,t=2,p=1", None);
        assert_eq!(torn, Err(InvalidPassword::TornHash));
    }
}
