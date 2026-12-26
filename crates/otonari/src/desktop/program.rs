//! The program that runs, and starting it again after an update.

use std::io;
use std::os::unix::process::CommandExt as _;
use std::path::PathBuf;
use std::process::Command;

/// What Linux adds to the name once an update has taken the place of what runs.
const REPLACED: &str = " (deleted)";

/// Where this program is, or was before an update.
pub fn path() -> io::Result<PathBuf> {
    std::env::current_exe().map(original)
}

fn original(path: PathBuf) -> PathBuf {
    let text = path.to_str().and_then(|text| text.strip_suffix(REPLACED));
    text.map(PathBuf::from).unwrap_or(path)
}

/// Becomes the program that is in its place now, started the same way. Only returns when that
/// fails.
pub fn start_again() -> io::Error {
    match path() {
        Ok(program) => Command::new(program)
            .args(std::env::args_os().skip(1))
            .exec(),
        Err(error) => error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_update_does_not_change_where_it_is() {
        let place = PathBuf::from("/home/me/.local/bin/otonari");
        let replaced = PathBuf::from("/home/me/.local/bin/otonari (deleted)");
        assert_eq!(original(replaced), place);
        assert_eq!(original(place.clone()), place);
        assert!(path().unwrap().is_file());
    }
}
