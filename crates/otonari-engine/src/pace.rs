//! Adds long lists to a speaker's queue so slowly that it still answers everything else.

use std::time::Duration;

use otonari_sonos::{Rest, Speaker, SpeakerError};
use tokio::time::sleep;

use crate::start::Turn;

/// How often a speaker may fail to answer before the rest of a list is given up.
const FAILURES: usize = 5;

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

impl Pace {
    /// Until `rest` is empty, or `turn` is over.
    pub async fn add(self, speaker: Speaker, mut rest: Rest, turn: Turn) {
        let (mut wait, mut failures) = (self.first, 0);
        while !rest.is_empty() {
            tokio::select! {
                () = turn.over() => return,
                () = sleep(wait) => {}
            }
            wait = self.between;
            match speaker.extend(&mut rest, &turn).await {
                Ok(()) => failures = 0,
                Err(SpeakerError::QueueChanged) => {
                    tracing::debug!(left = rest.len(), "the queue has other music now");
                    return;
                }
                Err(error) => {
                    failures += 1;
                    let gives_up = failures == FAILURES;
                    let error = &error as &dyn std::error::Error;
                    tracing::warn!(error, left = rest.len(), gives_up, "a list does not grow");
                    if gives_up {
                        return;
                    }
                }
            }
        }
    }
}
