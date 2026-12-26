//! The checksums of a release.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use minisign_verify::{PublicKey, Signature};
use semver::Version;
use sha2::{Digest as _, Sha256};

use crate::UpdateError;

#[derive(Debug)]
pub struct Sums(BTreeMap<String, String>);

impl Sums {
    /// Only when `key` signed them for this `version`.
    pub fn signed(
        key: &str,
        list: &[u8],
        signature: &[u8],
        version: &Version,
    ) -> Result<Self, UpdateError> {
        let unsigned = |_| UpdateError::Unsigned;
        let key = PublicKey::decode(key).map_err(unsigned)?;
        let signature = String::from_utf8_lossy(signature);
        let signature = Signature::decode(&signature).map_err(unsigned)?;
        key.verify(list, &signature, false).map_err(unsigned)?;
        let signed = signature.trusted_comment();
        if signed != format!("otonari {version}") {
            return Err(UpdateError::OtherRelease(signed.to_owned()));
        }
        Ok(Self(parse(&String::from_utf8_lossy(list))))
    }

    pub fn of(&self, name: &str) -> Result<&str, UpdateError> {
        let sum = self.0.get(name).map(String::as_str);
        sum.ok_or_else(|| UpdateError::Damaged(name.into()))
    }

    pub fn check(&self, name: &str, content: &[u8]) -> Result<(), UpdateError> {
        if self.of(name)? == sum(content) {
            Ok(())
        } else {
            Err(UpdateError::Damaged(name.into()))
        }
    }
}

/// Lines of `sha256sum`: the sum, a space, a space or a star, and the name.
fn parse(list: &str) -> BTreeMap<String, String> {
    let lines = list.lines().filter_map(|line| {
        let (sum, name) = line.split_once(' ')?;
        let name = name.strip_prefix([' ', '*'])?;
        let is_sum = sum.len() == 64 && sum.bytes().all(|byte| byte.is_ascii_hexdigit());
        is_sum.then(|| (name.to_owned(), sum.to_ascii_lowercase()))
    });
    lines.collect()
}

fn sum(content: &[u8]) -> String {
    let digest = Sha256::digest(content);
    digest.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whole_lines_count() {
        let sum = "A".repeat(64);
        let sums = parse(&format!("{sum}  one\n{sum} *two\nshort  three\nnonsense\n"));
        assert_eq!(sums.keys().collect::<Vec<_>>(), ["one", "two"]);
        assert_eq!(sums["one"], "a".repeat(64));
    }

    #[test]
    fn a_changed_file_is_refused() {
        let sums = Sums(parse(&format!("{}  file", sum(b"right"))));
        assert!(sums.check("file", b"right").is_ok());
        assert!(matches!(
            sums.check("file", b"wrong"),
            Err(UpdateError::Damaged(_))
        ));
        assert!(matches!(
            sums.check("other", b""),
            Err(UpdateError::Damaged(_))
        ));
    }
}
