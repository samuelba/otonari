//! Where Otonari keeps its files.

use std::path::PathBuf;

/// `~/.local/share/otonari`.
pub fn data() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|dirs| dirs.data_dir().join("otonari"))
}
