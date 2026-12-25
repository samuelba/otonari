//! What every app with a screen needs to know, whatever it is drawn with. Times are Unix times in
//! milliseconds, because WebAssembly has no clock of its own.

mod dial;
mod made;
mod menu;
mod pressed;
mod room;
mod searches;
mod shelf;
mod sort;

pub use dial::Dials;
pub use made::{MOODS, Made, PERIODS};
pub use menu::{Choice, Menu, Stage, Subject, edit_begun, edit_done, save_done};
pub use pressed::{Presses, foresee, outcome};
pub use room::{Followed, Place, explain, hint, silence};
pub use searches::Searches;
pub use shelf::{HOME, List, Shelf, Shelves};
pub use sort::{aside, edge_speed, landing};

/// Enough to listen to for most of a day.
pub const PLAYS_AT_MOST: usize = 200;

/// `4:05` or `1:00:00`.
pub fn time(ms: u64) -> String {
    let seconds = ms / 1000;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_short() {
        assert_eq!(time(0), "0:00");
        assert_eq!(time(171_900), "2:51");
        assert_eq!(time(3_725_000), "1:02:05");
    }
}
