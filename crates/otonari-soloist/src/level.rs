//! The volume. Soloist cannot mute, and it can jump to full volume when it starts to play
//! (<https://github.com/spotify/soloist/issues/23>), so what somebody wanted is kept here and
//! asked for again.

use std::time::Duration;

use otonari_core::Volume;
use tokio::time::Instant;

/// How long a volume nobody asked for is taken back after the music starts.
const START: Duration = Duration::from_secs(3);
/// How long Soloist may still report what it did before a command.
const ECHO: Duration = Duration::from_secs(1);
/// Soloist has 16 steps, and tells the one it took.
const STEP: u8 = 7;
/// Somebody else may insist.
const ATTEMPTS: u8 = 5;

#[derive(Debug, Clone)]
pub struct Level {
    wanted: Volume,
    muted: bool,
    /// Until when other volumes are taken back, and how often.
    guard: Option<(Instant, u8)>,
    /// What it calls the volume it was asked for.
    took: Option<Volume>,
}

impl Level {
    pub const fn new(wanted: Volume) -> Self {
        Self {
            wanted,
            muted: false,
            guard: None,
            took: None,
        }
    }

    pub const fn volume(&self) -> Volume {
        self.wanted
    }

    pub const fn is_muted(&self) -> bool {
        self.muted
    }

    /// What Soloist should be at.
    pub fn target(&self) -> Volume {
        if self.muted {
            Volume::default()
        } else {
            self.wanted
        }
    }

    pub fn set(&mut self, volume: Volume) {
        self.wanted = volume;
        self.muted = false;
        self.took = None;
        self.hold(ECHO);
    }

    /// No louder than `limit` from now on. Tells whether it was louder.
    pub fn cap(&mut self, limit: Volume) -> bool {
        let is_louder = self.wanted > limit;
        if is_louder {
            self.wanted = limit;
            self.took = None;
            self.hold(ECHO);
        }
        is_louder
    }

    pub fn mute(&mut self, muted: bool) {
        self.muted = muted;
        self.took = None;
        self.hold(ECHO);
    }

    /// Music is about to be heard.
    pub fn starts(&mut self) {
        self.hold(START);
    }

    fn hold(&mut self, time: Duration) {
        let until = Instant::now() + time;
        let until = self.guard.map_or(until, |(before, _)| before.max(until));
        self.guard = Some((until, ATTEMPTS));
    }

    /// Takes note of what Soloist is at. Returns what to ask it for instead.
    pub fn reported(&mut self, volume: Volume) -> Option<Volume> {
        let target = self.target();
        if volume == target || self.took == Some(volume) {
            return None;
        }
        let guard = self.guard.as_mut();
        let guard = guard.filter(|(until, attempts)| *until > Instant::now() && *attempts > 0);
        match guard {
            Some(_) if volume.percent().abs_diff(target.percent()) < STEP => {
                self.took = Some(volume);
                None
            }
            Some((_, attempts)) => {
                *attempts -= 1;
                Some(target)
            }
            None => {
                self.wanted = volume;
                self.muted = false;
                self.took = None;
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn at(percent: u8) -> Volume {
        Volume::new(percent)
    }

    #[tokio::test(start_paused = true)]
    async fn a_jump_at_the_start_is_taken_back() {
        let mut level = Level::new(at(20));
        level.starts();
        assert_eq!(level.reported(at(100)), Some(at(20)));
        assert_eq!(level.reported(at(18)), None);
        assert_eq!(level.volume(), at(20));
        tokio::time::advance(START).await;
        assert_eq!(level.reported(at(60)), None);
        assert_eq!(
            level.volume(),
            at(60),
            "somebody turned it up in another app"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn an_echo_does_not_undo_a_command() {
        let mut level = Level::new(at(20));
        level.starts();
        level.set(at(30));
        level.set(at(50));
        assert_eq!(level.reported(at(31)), Some(at(50)));
        tokio::time::advance(ECHO).await;
        assert_eq!(
            level.reported(at(100)),
            Some(at(50)),
            "the start still counts"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn who_insists_wins() {
        let mut level = Level::new(at(20));
        level.starts();
        for _ in 0..ATTEMPTS {
            assert_eq!(level.reported(at(80)), Some(at(20)));
        }
        assert_eq!(level.reported(at(80)), None);
        assert_eq!(level.volume(), at(80));
    }

    #[tokio::test(start_paused = true)]
    async fn muting_remembers_the_volume() {
        let mut level = Level::new(at(40));
        level.mute(true);
        assert_eq!((level.target(), level.volume()), (at(0), at(40)));
        assert_eq!(level.reported(at(0)), None);
        assert!(level.cap(at(30)) && !level.cap(at(35)));
        assert_eq!((level.target(), level.volume()), (at(0), at(30)));
        level.mute(false);
        assert_eq!(level.target(), at(30));
        level.mute(true);
        tokio::time::advance(ECHO).await;
        assert_eq!(level.reported(at(50)), None);
        assert!(!level.is_muted(), "another app turned it up");
        assert_eq!(level.volume(), at(50));
    }
}
