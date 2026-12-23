//! Lets a pause reach music that is still being prepared. Without this, a pause could overtake the
//! command that starts the music, and the music would start after it.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use otonari_core::OutputId;

use crate::engine::lock;

/// By the room or device the music will play on.
#[derive(Debug, Default)]
pub struct Starts(Mutex<BTreeMap<OutputId, Preparing>>);

#[derive(Debug, Default)]
struct Preparing {
    commands: usize,
    is_paused: bool,
}

/// A command that will start music, until this is dropped.
#[derive(Debug)]
pub struct Start {
    starts: Arc<Starts>,
    output: OutputId,
}

impl Starts {
    /// Whoever starts music later wants it, whatever was paused before.
    pub fn begin(self: &Arc<Self>, output: &OutputId) -> Start {
        let mut starts = lock(&self.0);
        let preparing = starts.entry(output.clone()).or_default();
        preparing.commands += 1;
        preparing.is_paused = false;
        Start {
            starts: self.clone(),
            output: output.clone(),
        }
    }

    /// Tells whether there was music on its way.
    pub fn pause(&self, output: &OutputId) -> bool {
        let mut starts = lock(&self.0);
        let preparing = starts.get_mut(output);
        preparing
            .map(|preparing| preparing.is_paused = true)
            .is_some()
    }
}

impl Start {
    /// The same wish, for something that looks after it longer.
    pub fn also(&self) -> Self {
        let mut starts = lock(&self.starts.0);
        starts.entry(self.output.clone()).or_default().commands += 1;
        Self {
            starts: self.starts.clone(),
            output: self.output.clone(),
        }
    }

    pub fn is_wanted(&self) -> bool {
        let starts = lock(&self.starts.0);
        starts.get(&self.output).is_none_or(|one| !one.is_paused)
    }
}

impl Drop for Start {
    fn drop(&mut self) {
        let mut starts = lock(&self.starts.0);
        if let Some(preparing) = starts.get_mut(&self.output) {
            preparing.commands -= 1;
            if preparing.commands == 0 {
                starts.remove(&self.output);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pause_counts_until_somebody_starts_again() {
        let room = "sonos:RINCON_1".parse().unwrap();
        let starts = Arc::new(Starts::default());
        assert!(!starts.pause(&room), "nothing was on its way");
        let first = starts.begin(&room);
        assert!(first.is_wanted());
        assert!(starts.pause(&room));
        assert!(!first.is_wanted());
        let second = starts.begin(&room);
        assert!(first.is_wanted() && second.is_wanted());
        drop(first);
        assert!(starts.pause(&room));
        let still = second.also();
        drop(second);
        assert!(!still.is_wanted());
        drop(still);
        assert!(!starts.pause(&room));
        assert!(starts.begin(&room).is_wanted());
    }
}
