//! Where Otonari keeps its files.

use std::path::{Path, PathBuf};

/// `~/.local/share/otonari`.
pub fn data() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|dirs| dirs.data_dir().join("otonari"))
}

/// `~/.cache/otonari`.
pub fn cache() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|dirs| dirs.cache_dir().join("otonari"))
}

/// Where AI agents connect.
pub fn socket(folder: &Path) -> PathBuf {
    folder.join("mcp.sock")
}
