//! Adds long lists to a speaker's queue so slowly that it still answers everything else.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use otonari_core::OutputId;
use otonari_sonos::{Cue, Rest, Speaker, SpeakerError};
use tokio::sync::{Notify, watch};
use tokio::time::{sleep, timeout};

use crate::engine::lock;
use crate::start::Turn;

/// How often a speaker may fail to answer before the rest of a list is given up.
const FAILURES: usize = 5;
/// How long somebody who skips waits for the next song of a list.
const PATIENCE: Duration = Duration::from_secs(5);

/// An older speaker that plays is busy for about a second with every track.
#[derive(Debug, Clone, Copy)]
pub struct Pace {
    /// Until the first track. Whoever has just chosen a song often chooses another one.
    pub first: Duration,
    pub between: Duration,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            first: Duration::from_secs(10),
            between: Duration::from_secs(5),
        }
    }
}

/// The lists that are still growing, by the leader of the group they play in.
#[derive(Debug, Default)]
pub struct Growing(Mutex<BTreeMap<OutputId, Growth>>);

/// How far a list is, for others. Over once its [`Progress`] is dropped.
#[derive(Debug)]
struct Growth {
    left: watch::Receiver<usize>,
    hurry: Arc<Notify>,
    seat: watch::Sender<Seat>,
}

/// Where a list grows, and for how long.
#[derive(Debug, Clone)]
pub struct Seat {
    pub output: OutputId,
    pub speaker: Speaker,
    pub turn: Turn,
}

/// Belongs to whoever adds the list.
#[derive(Debug)]
pub struct Progress {
    left: watch::Sender<usize>,
    hurry: Arc<Notify>,
    seat: watch::Receiver<Seat>,
}

/// Wanted as long as the list stays where it is.
struct Stay<'a> {
    turn: &'a Turn,
    seat: &'a watch::Receiver<Seat>,
}

impl Cue for Stay<'_> {
    fn is_wanted(&self) -> bool {
        !self.is_replaced()
    }

    fn is_replaced(&self) -> bool {
        self.turn.is_over() || self.seat.has_changed().unwrap_or(true)
    }

    fn started(&mut self) {}
}

impl Growing {
    pub fn begin(&self, seat: Seat, left: usize) -> Progress {
        let (left, left_receiver) = watch::channel(left);
        let hurry = Arc::new(Notify::new());
        let output = seat.output.clone();
        let (sender, receiver) = watch::channel(seat);
        let growth = Growth {
            left: left_receiver,
            hurry: hurry.clone(),
            seat: sender,
        };
        lock(&self.0).insert(output, growth);
        Progress {
            left,
            hurry,
            seat: receiver,
        }
    }

    /// Has the list that grows in `from` go on in `seat`, or end without one. Other music may have
    /// ended it already.
    pub fn follow(&self, from: &OutputId, seat: Option<Seat>) {
        let mut lists = lock(&self.0);
        let list = lists.remove(from);
        let list = list.filter(|growth| !growth.seat.borrow().turn.is_over());
        if let Some((growth, seat)) = list.zip(seat) {
            let output = seat.output.clone();
            growth.seat.send_replace(seat);
            lists.insert(output, growth);
        }
    }

    /// How many items are not in the queue of `output` yet.
    pub fn left(&self, output: &OutputId) -> usize {
        let mut lists = lock(&self.0);
        lists.retain(|_, growth| growth.left.has_changed().is_ok());
        lists.get(output).map_or(0, |growth| *growth.left.borrow())
    }

    /// Has the next item added at once, unless one was added since `before` were left. `false` when
    /// none came.
    pub async fn hurry(&self, output: &OutputId, before: usize) -> bool {
        let growth = |growth: &Growth| (growth.left.clone(), growth.hurry.clone());
        let Some((mut left, hurry)) = lock(&self.0).get(output).map(growth) else {
            return false;
        };
        if *left.borrow() >= before {
            hurry.notify_one();
        }
        let grown = left.wait_for(|left| *left < before);
        matches!(timeout(PATIENCE, grown).await, Ok(Ok(_)))
    }
}

impl Pace {
    /// Until `rest` is empty, or its turn is over. Returns where it was last.
    pub async fn add(self, mut rest: Rest, mut progress: Progress) -> Option<OutputId> {
        let (mut wait, mut failures) = (self.first, 0);
        let mut last = None;
        while !rest.is_empty() {
            let seat = progress.seat.borrow_and_update().clone();
            last = Some(seat.output);
            tokio::select! {
                () = seat.turn.over() => return last,
                moved = progress.seat.changed() => match moved {
                    Ok(()) => continue,
                    Err(_) => return last,
                },
                () = progress.hurry.notified() => {}
                () = sleep(wait) => {}
            }
            wait = self.between;
            let cue = Stay {
                turn: &seat.turn,
                seat: &progress.seat,
            };
            let added = seat.speaker.extend(&mut rest, &cue).await;
            progress.left.send_replace(rest.len());
            match added {
                Ok(()) => failures = 0,
                Err(SpeakerError::QueueChanged) => {
                    tracing::debug!(left = rest.len(), "the queue has other music now");
                    return last;
                }
                Err(error) => {
                    failures += 1;
                    let gives_up = failures == FAILURES;
                    let error = &error as &dyn std::error::Error;
                    tracing::warn!(error, left = rest.len(), gives_up, "a list does not grow");
                    if gives_up {
                        return last;
                    }
                }
            }
        }
        last
    }
}

#[cfg(test)]
mod tests {
    use otonari_sonos::Network;

    use super::*;
    use crate::start::Starts;

    fn seat(output: &OutputId, starts: &Starts) -> Seat {
        let address = "127.0.0.1:9".parse().unwrap();
        Seat {
            output: output.clone(),
            speaker: Speaker::new(Network::new().unwrap(), address),
            turn: starts.take_queue(output),
        }
    }

    #[tokio::test]
    async fn a_list_moves_unless_other_music_has_ended_it() {
        let [office, kitchen] = ["sonos:RINCON_1", "sonos:RINCON_2"].map(|id| id.parse().unwrap());
        let (growing, starts) = (Growing::default(), Starts::default());
        let progress = growing.begin(seat(&office, &starts), 3);
        growing.follow(&office, Some(seat(&kitchen, &starts)));
        assert_eq!((growing.left(&office), growing.left(&kitchen)), (0, 3));
        assert_eq!(progress.seat.borrow().output, kitchen);
        starts.take_queue(&kitchen);
        growing.follow(&kitchen, Some(seat(&office, &starts)));
        assert_eq!((growing.left(&office), growing.left(&kitchen)), (0, 0));
        assert!(progress.seat.has_changed().is_err(), "it has ended");
    }

    #[tokio::test]
    async fn a_list_ends_when_nobody_goes_on_with_it() {
        let office: OutputId = "sonos:RINCON_1".parse().unwrap();
        let growing = Growing::default();
        let progress = growing.begin(seat(&office, &Starts::default()), 3);
        growing.follow(&office, None);
        assert_eq!(growing.left(&office), 0);
        assert!(progress.seat.has_changed().is_err());
    }

    #[tokio::test]
    async fn whoever_hurries_also_gets_what_came_just_before() {
        let room: OutputId = "sonos:RINCON_1".parse().unwrap();
        let growing = Growing::default();
        assert!(!growing.hurry(&room, 0).await, "nothing grows there");
        let progress = growing.begin(seat(&room, &Starts::default()), 1);
        let before = growing.left(&room);
        progress.left.send_replace(0);
        drop(progress);
        assert!(growing.hurry(&room, before).await);
        assert_eq!(growing.left(&room), 0);
    }

    #[tokio::test]
    async fn nobody_waits_for_a_list_that_was_given_up() {
        let room: OutputId = "sonos:RINCON_1".parse().unwrap();
        let growing = Growing::default();
        let progress = growing.begin(seat(&room, &Starts::default()), 4);
        assert_eq!(growing.left(&room), 4);
        let (came, ()) = tokio::join!(growing.hurry(&room, 4), async {
            progress.hurry.notified().await;
            drop(progress);
        });
        assert!(!came);
        assert_eq!(growing.left(&room), 0);
    }
}
