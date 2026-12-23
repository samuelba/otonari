use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a volume is between 0 and 100, not {0}")]
pub struct InvalidVolume(u8);

/// A volume in percent.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(try_from = "u8", into = "u8")]
pub struct Volume(u8);

impl Volume {
    pub const MAX: Self = Self(100);

    /// `percent`, or 100 if it is more. For what a speaker reports, not for what somebody asks for.
    pub const fn new(percent: u8) -> Self {
        if percent > 100 {
            Self::MAX
        } else {
            Self(percent)
        }
    }

    pub const fn percent(self) -> u8 {
        self.0
    }

    /// The volume to use where `cap` is the loudest allowed.
    #[must_use]
    pub fn capped(self, cap: Option<Self>) -> Self {
        cap.map_or(self, |cap| self.min(cap))
    }
}

impl TryFrom<u8> for Volume {
    type Error = InvalidVolume;

    fn try_from(percent: u8) -> Result<Self, Self::Error> {
        if percent > Self::MAX.0 {
            return Err(InvalidVolume(percent));
        }
        Ok(Self(percent))
    }
}

impl From<Volume> for u8 {
    fn from(volume: Volume) -> Self {
        volume.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn too_loud_is_an_error_not_full_volume() {
        assert_eq!(Volume::new(255), Volume::MAX);
        assert!(serde_json::from_str::<Volume>("180").is_err());
        assert_eq!(serde_json::from_str::<Volume>("100").unwrap(), Volume::MAX);
    }

    #[test]
    fn a_cap_only_lowers() {
        let cap = Some(Volume::new(25));
        assert_eq!(Volume::new(80).capped(cap), Volume::new(25));
        assert_eq!(Volume::new(10).capped(cap), Volume::new(10));
        assert_eq!(Volume::new(80).capped(None), Volume::new(80));
    }
}
