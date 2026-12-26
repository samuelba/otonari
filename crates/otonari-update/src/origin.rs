//! How this Otonari came to this computer.

use std::path::{Path, PathBuf};

use semver::Version;

/// What `install.sh` writes into `~/.local/share`.
const MARK: &str = "otonari/install-method";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    /// From `install.sh`, which can also update it.
    Script {
        /// What is in place now, maybe newer than what runs.
        installed: Option<Version>,
    },
    /// From a package, or built by hand.
    Other,
}

impl Origin {
    /// Of the program at `running`.
    pub fn of(running: &Path) -> Self {
        let Some(folders) = directories::BaseDirs::new() else {
            return Self::Other;
        };
        let Some(programs) = folders.executable_dir() else {
            return Self::Other;
        };
        let mark = std::fs::read_to_string(folders.data_dir().join(MARK));
        Self::read(&mark.unwrap_or_default(), running, &placed(programs))
    }

    fn read(mark: &str, running: &Path, placed: &Path) -> Self {
        let value = |key: &str| {
            let mut pairs = mark.lines().filter_map(|line| line.split_once('='));
            pairs.find(|(name, _)| *name == key).map(|(_, value)| value)
        };
        if value("method") != Some("script") || running != placed {
            return Self::Other;
        }
        let installed = value("version").and_then(|version| Version::parse(version).ok());
        Self::Script { installed }
    }
}

/// Where the installer puts the program, without links, as the system names what runs.
fn placed(programs: &Path) -> PathBuf {
    let programs = std::fs::canonicalize(programs).unwrap_or_else(|_| programs.to_owned());
    programs.join("otonari")
}

#[cfg(test)]
mod tests {
    use super::*;

    const MARK: &str = "method=script\nversion=0.3.0\n";

    #[test]
    fn only_what_the_installer_placed_is_its_own() {
        let placed = Path::new("/home/me/.local/bin/otonari");
        let installed = Some(Version::new(0, 3, 0));
        assert_eq!(
            Origin::read(MARK, placed, placed),
            Origin::Script { installed }
        );
        let installed = None;
        assert_eq!(
            Origin::read("method=script", placed, placed),
            Origin::Script { installed }
        );
        let built = Path::new("/home/me/otonari/target/release/otonari");
        assert_eq!(Origin::read(MARK, built, placed), Origin::Other);
        assert_eq!(Origin::read("", placed, placed), Origin::Other);
        assert_eq!(
            Origin::of(Path::new("/nowhere/otonari")),
            Origin::Other,
            "not in the folder for programs"
        );
    }

    #[test]
    fn a_linked_folder_is_the_same_folder() {
        let folder = tempfile::tempdir().unwrap();
        let real = folder.path().canonicalize().unwrap().join("real");
        let link = folder.path().join("link");
        std::fs::create_dir(&real).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert_eq!(placed(&link), real.join("otonari"));
        let missing = folder.path().join("missing");
        assert_eq!(placed(&missing), missing.join("otonari"));
    }
}
