//! Lets a pause, or other music, reach music that is still being prepared. Without this, a pause
//! could overtake the command that starts the music, and the music would start after it.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use otonari_core::OutputId;
use otonari_sonos::Cue;
use tokio::sync::watch;

use crate::engine::lock;

/// By the room or device the music will play on.
#[derive(Debug, Default)]
pub struct Starts {
    preparing: Mutex<BTreeMap<OutputId, Preparing>>,
    /// How often other music was chosen.
    turns: Turns,
    /// How often other music was put into the queue.
    lists: Turns,
}

type Turns = Mutex<BTreeMap<OutputId, watch::Sender<u64>>>;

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

/// Lasts until the next one for the same output, or until the engine closes.
#[derive(Debug, Clone)]
pub struct Turn {
    mine: u64,
    latest: watch::Receiver<u64>,
}

impl Turn {
    pub fn is_over(&self) -> bool {
        self.latest.has_changed().is_err() || *self.latest.borrow() != self.mine
    }

    pub async fn over(&self) {
        // Fails when the engine is gone.
        let _ = self
            .latest
            .clone()
            .wait_for(|latest| *latest != self.mine)
            .await;
    }
}

impl Cue for Turn {
    fn is_wanted(&self) -> bool {
        !self.is_over()
    }

    fn is_replaced(&self) -> bool {
        self.is_over()
    }

    fn started(&mut self) {}
}

impl Starts {
    /// Ends the turn of whatever was chosen for `output` before.
    pub fn take_turn(&self, output: &OutputId) -> Turn {
        take(&self.turns, output)
    }

    /// Ends the turn of the list that was in the queue of `output` before. Until then it may go on
    /// growing, because what was chosen instead may turn out not to play.
    pub fn take_queue(&self, output: &OutputId) -> Turn {
        take(&self.lists, output)
    }

    pub fn end_all_turns(&self) {
        lock(&self.turns).clear();
        lock(&self.lists).clear();
    }

    /// Whoever starts music later wants it, whatever was paused before.
    pub fn begin(self: &Arc<Self>, output: &OutputId) -> Start {
        let mut starts = lock(&self.preparing);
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
        let mut starts = lock(&self.preparing);
        let preparing = starts.get_mut(output);
        preparing
            .map(|preparing| preparing.is_paused = true)
            .is_some()
    }
}

fn take(turns: &Turns, output: &OutputId) -> Turn {
    let mut turns = lock(turns);
    let turn = turns.entry(output.clone()).or_default();
    turn.send_modify(|latest| *latest += 1);
    let latest = turn.subscribe();
    let mine = *latest.borrow();
    Turn { mine, latest }
}

impl Start {
    /// The same wish, for something that looks after it longer.
    pub fn also(&self) -> Self {
        let mut starts = lock(&self.starts.preparing);
        starts.entry(self.output.clone()).or_default().commands += 1;
        Self {
            starts: self.starts.clone(),
            output: self.output.clone(),
        }
    }

    pub fn is_wanted(&self) -> bool {
        let starts = lock(&self.starts.preparing);
        starts.get(&self.output).is_none_or(|one| !one.is_paused)
    }
}

impl Drop for Start {
    fn drop(&mut self) {
        let mut starts = lock(&self.starts.preparing);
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

    #[tokio::test]
    async fn a_turn_ends_when_somebody_chooses_other_music() {
        let [office, kitchen] = ["sonos:RINCON_1", "sonos:RINCON_2"].map(|id| id.parse().unwrap());
        let starts = Starts::default();
        let first = starts.take_turn(&office);
        let elsewhere = starts.take_turn(&kitchen);
        assert!(!first.is_over());
        let (second, ()) = tokio::join!(async { starts.take_turn(&office) }, first.over());
        assert!(first.is_over() && !second.is_over() && !elsewhere.is_over());
        starts.end_all_turns();
        second.over().await;
        assert!(second.is_over() && elsewhere.is_over());
    }
}
