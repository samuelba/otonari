//! What Soloist does, put together from what it tells.

use otonari_core::{DeviceId, Item, LocalPlayer, LocalStage, Playback, Queue, Status, Volume};

use crate::level::Level;
use crate::log::Line;
use crate::wire::{Message, Options, Position, whole};
use crate::{View, now_ms};

#[derive(Debug)]
pub struct Player {
    pub level: Level,
    stage: LocalStage,
    until: Option<u64>,
    device: Option<DeviceId>,
    account: Option<String>,
    is_active: bool,
    has_played: bool,
    playback: Playback,
    upcoming: Vec<Item>,
}

impl Player {
    pub fn new(volume: Volume) -> Self {
        Self {
            level: Level::new(volume),
            stage: LocalStage::Starting,
            until: None,
            device: None,
            account: None,
            is_active: false,
            has_played: false,
            playback: Playback::default(),
            upcoming: Vec::new(),
        }
    }

    pub const fn is_active(&self) -> bool {
        self.is_active
    }

    /// Another run: only the volume stays.
    pub fn begin(&mut self, device: Option<DeviceId>) {
        *self = Self {
            level: self.level.clone(),
            stage: self.stage,
            device,
            ..Self::new(Volume::default())
        };
    }

    pub const fn set_stage(&mut self, stage: LocalStage) {
        self.stage = stage;
    }

    pub fn view(&self) -> View {
        let mut view = View {
            local: LocalPlayer {
                stage: self.stage,
                until: self.until,
                profile: None,
            },
            device: self.device.clone(),
            account: self.account.clone(),
            is_active: self.is_active,
            volume: self.level.volume(),
            muted: self.level.is_muted(),
            playback: Playback::default(),
            queue: Queue::default(),
        };
        // Otherwise it tells what the account played last, wherever that was.
        if self.is_active {
            view.playback = self.playback.clone();
            let current = view.playback.item.iter();
            view.queue = Queue {
                items: current.chain(&self.upcoming).cloned().collect(),
                current: view.playback.item.is_some().then_some(1),
                version: 0,
                read_only: true,
                coming: 0,
            };
        }
        view
    }

    pub fn printed(&mut self, line: Line) {
        match line {
            Line::DaysLeft(days) => self.until = Some(now_ms() / 1000 + days * 24 * 60 * 60),
            Line::Device(device) => self.device = Some(device),
            Line::Account(account) => self.account = Some(account),
            Line::NoKey | Line::Taken | Line::Other => {}
        }
    }

    /// Returns the volume to ask for, if it is not as it should be.
    pub fn told(&mut self, message: Message) -> Option<Volume> {
        let was_active = self.is_active;
        let before = self.playback.status;
        let mut reported = None;
        match message {
            Message::AuthState {
                logged_in,
                is_active,
            } => {
                self.stage = if logged_in {
                    LocalStage::Ready
                } else {
                    LocalStage::Unpaired
                };
                self.is_active = logged_in && is_active;
            }
            Message::PlaybackState {
                status,
                item,
                position,
                volume,
                is_active,
                options,
            } => {
                self.is_active = is_active.unwrap_or(self.is_active);
                self.playback.item = item.and_then(crate::wire::Entity::item);
                self.playback.status = status.into();
                self.move_to(position);
                self.choose(&options);
                reported = volume;
            }
            Message::TrackChanged { item } => {
                self.playback.item = item.item();
                self.playback.position_ms = 0;
                self.playback.measured_at_ms = now_ms();
            }
            Message::PlaybackChanged { status } => {
                self.keep_position();
                self.playback.status = status.into();
            }
            Message::VolumeChanged { volume } => reported = Some(volume),
            Message::DeviceChanged { is_active } => self.is_active = is_active,
            Message::OptionsChanged { options } => self.choose(&options),
            Message::PositionSync { position } => self.move_to(position),
            Message::QueueChanged { upcoming } => {
                let items = upcoming.into_iter();
                self.upcoming = items.filter_map(crate::wire::Queued::item).collect();
            }
            Message::CommandResult { .. } | Message::Error { .. } | Message::Unknown => {}
        }
        if !self.is_active {
            return None;
        }
        // The jump comes with the sound, and loading can take a while.
        let status = self.playback.status;
        let starts = matches!(status, Status::Playing | Status::Loading) && status != before;
        let first_sound = starts && !self.has_played;
        self.has_played |= status == Status::Playing;
        if !was_active || first_sound {
            self.level.starts();
            return Some(self.level.target());
        }
        #[allow(clippy::cast_possible_truncation)] // at most 100
        let reported = reported.map(|volume| Volume::new(whole(volume.min(100.0)) as u8));
        self.level.reported(reported?)
    }

    fn move_to(&mut self, position: Position) {
        self.playback.position_ms = whole(position.position_ms);
        self.playback.measured_at_ms = match whole(position.timestamp_ms) {
            0 => now_ms(),
            measured_at => measured_at,
        };
    }

    /// Where the music is now, before it stops or goes on.
    fn keep_position(&mut self) {
        let now = now_ms();
        self.playback.position_ms = self.playback.position_at(now);
        self.playback.measured_at_ms = now;
    }

    fn choose(&mut self, options: &Options) {
        self.playback.shuffle = options.shuffle;
        self.playback.repeat = options.repeat();
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    const TRACK: &str = "spotify:track:4uLU6hMCjMI75M1A2tKUQC";

    fn tell(player: &mut Player, message: Value) -> Option<Volume> {
        player.told(serde_json::from_value(message).unwrap())
    }

    fn state(status: &str, is_active: bool, volume: u8) -> Value {
        json!({
            "type": "playback_state", "status": status, "is_active": is_active, "volume": volume,
            "item": {"uri": TRACK, "decorations": {"identity": {"name": "Song"}}},
            "position": {"position_ms": 1000, "timestamp_ms": 5000, "speed": 1.0},
            "options": {"shuffle": true, "repeat": "context"},
        })
    }

    #[tokio::test]
    async fn what_plays_elsewhere_is_not_shown() {
        let mut player = Player::new(Volume::new(20));
        tell(
            &mut player,
            json!({"type": "auth_state", "logged_in": true}),
        );
        assert_eq!(tell(&mut player, state("paused", false, 90)), None);
        let view = player.view();
        assert_eq!(view.local.stage, LocalStage::Ready);
        assert_eq!(view.playback, Playback::default());
        assert_eq!(view.volume, Volume::new(20), "it is not in use yet");

        let quiet = Some(Volume::new(20));
        assert_eq!(tell(&mut player, state("paused", true, 90)), quiet);
        let playback = player.view().playback;
        assert_eq!(playback.item.unwrap().title, "Song");
        assert_eq!(
            (playback.position_ms, playback.measured_at_ms),
            (1000, 5000)
        );
        assert!(playback.shuffle);
        assert_eq!(player.view().queue.items.len(), 1);
    }

    #[tokio::test]
    async fn the_first_sound_is_as_loud_as_wanted() {
        let mut player = Player::new(Volume::new(20));
        let quiet = Some(Volume::new(20));
        assert_eq!(tell(&mut player, state("paused", true, 20)), quiet);
        let plays = json!({"type": "playback_changed", "status": "playing"});
        assert_eq!(tell(&mut player, plays.clone()), quiet);
        let jump = json!({"type": "volume_changed", "volume": 100});
        assert_eq!(tell(&mut player, jump), quiet);
        assert_eq!(tell(&mut player, plays), None);
        assert_eq!(player.view().volume, Volume::new(20));
    }

    #[tokio::test(start_paused = true)]
    async fn a_slow_start_is_watched_until_it_is_heard() {
        let mut player = Player::new(Volume::new(20));
        let quiet = Some(Volume::new(20));
        tell(&mut player, state("buffering", true, 20));
        tokio::time::advance(std::time::Duration::from_secs(10)).await;
        assert_eq!(tell(&mut player, state("playing", true, 20)), quiet);
        let jump = json!({"type": "volume_changed", "volume": 100});
        assert_eq!(tell(&mut player, jump), quiet);
        assert_eq!(player.view().volume, Volume::new(20));
    }

    #[tokio::test]
    async fn a_new_run_starts_over_with_the_same_volume() {
        let mut player = Player::new(Volume::new(20));
        player.printed(Line::Account("sam".into()));
        player.printed(Line::DaysLeft(3));
        tell(&mut player, state("playing", true, 20));
        assert!(player.view().local.until.unwrap() > now_ms() / 1000 + 2 * 24 * 60 * 60);
        player.begin(None);
        let view = player.view();
        assert_eq!((view.account, view.local.until), (None, None));
        assert_eq!(view.playback, Playback::default());
        assert_eq!(view.volume, Volume::new(20));
    }
}
