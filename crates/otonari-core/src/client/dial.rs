//! Volumes that are being changed.

use std::collections::BTreeMap;

use crate::{OutputId, Volume};

/// How long a volume that was let go is shown while the speaker has not reported it.
const SETTLES_MS: u64 = 1500;

#[derive(Debug, Clone, Copy)]
struct Dial {
    value: f32,
    sent: Option<Volume>,
    busy: bool,
    held: bool,
    since: u64,
}

/// A volume is sent again only when the speaker has answered, so that a slow one is not flooded.
#[derive(Debug, Clone, Default)]
pub struct Dials(BTreeMap<OutputId, Dial>);

impl Dials {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether somebody moves a slider right now.
    pub fn is_held(&self) -> bool {
        self.0.values().any(|dial| dial.held)
    }

    /// Where the slider of `output` stands, if it was touched just now.
    pub fn value(&self, output: &OutputId) -> Option<f32> {
        self.0.get(output).map(|dial| dial.value)
    }

    /// The slider moved. Returns what to send now, which [`answered`](Self::answered) concludes.
    pub fn turn(&mut self, output: &OutputId, value: f32, now_ms: u64) -> Option<Volume> {
        let before = self.0.get(output);
        let dial = Dial {
            value,
            sent: before.and_then(|dial| dial.sent),
            busy: before.is_some_and(|dial| dial.busy),
            held: true,
            since: now_ms,
        };
        self.0.insert(output.clone(), dial);
        self.next(output)
    }

    pub fn let_go(&mut self, output: &OutputId, now_ms: u64) {
        if let Some(dial) = self.0.get_mut(output) {
            dial.held = false;
            dial.since = now_ms;
        }
    }

    /// The speaker took the last volume, or did not. Returns what to send next.
    pub fn answered(&mut self, output: &OutputId, is_done: bool) -> Option<Volume> {
        if !is_done {
            self.0.remove(output);
            return None;
        }
        if let Some(dial) = self.0.get_mut(output) {
            dial.busy = false;
        }
        self.next(output)
    }

    /// The speaker told its volume, which counts unless the slider is still moving.
    pub fn reported(&mut self, output: &OutputId) {
        let is_settled = |dial: &Dial| !dial.held && !dial.busy;
        if self.0.get(output).is_some_and(is_settled) {
            self.0.remove(output);
        }
    }

    /// Forgets what was let go a while ago.
    pub fn tick(&mut self, now_ms: u64) {
        self.0
            .retain(|_, dial| dial.held || dial.busy || now_ms < dial.since + SETTLES_MS);
    }

    fn next(&mut self, output: &OutputId) -> Option<Volume> {
        let dial = self.0.get_mut(output)?;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // between 0 and 100
        let volume = Volume::new(dial.value.round().clamp(0.0, 100.0) as u8);
        if dial.busy || dial.sent == Some(volume) {
            return None;
        }
        dial.busy = true;
        dial.sent = Some(volume);
        Some(volume)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_volume_at_a_time_and_then_the_latest() {
        let (room, mut dials) = (OutputId::Local, Dials::default());
        assert_eq!(dials.turn(&room, 40.2, 0), Some(Volume::new(40)));
        assert_eq!(dials.turn(&room, 45.0, 1), None);
        assert_eq!(dials.turn(&room, 50.0, 2), None);
        dials.reported(&room);
        assert_eq!(dials.value(&room), Some(50.0), "still moving");
        assert_eq!(dials.answered(&room, true), Some(Volume::new(50)));
        dials.let_go(&room, 3);
        assert_eq!(dials.answered(&room, true), None);
        assert_eq!(dials.value(&room), Some(50.0));
        dials.reported(&room);
        assert!(dials.is_empty());
    }

    #[test]
    fn a_volume_that_nobody_confirms_is_forgotten() {
        let (room, mut dials) = (OutputId::Local, Dials::default());
        dials.turn(&room, 40.0, 0);
        dials.tick(60_000);
        assert!(dials.is_held() && !dials.is_empty());
        dials.answered(&room, true);
        dials.let_go(&room, 60_000);
        assert!(!dials.is_held());
        dials.tick(60_000 + SETTLES_MS - 1);
        assert!(!dials.is_empty());
        dials.tick(60_000 + SETTLES_MS);
        assert!(dials.is_empty());
        dials.turn(&room, 40.0, 0);
        dials.answered(&room, false);
        assert!(dials.is_empty(), "it did not arrive");
    }
}
