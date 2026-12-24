//! Keeps everybody within their volume limit. A limit holds for a person's rooms, and wherever
//! their music plays or waits in a queue.
//!
//! What the engine knows about volumes and groups can be older than the last command, so everything
//! that counts here is asked from the speakers.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::future::join_all;
use otonari_core::{DeviceId, Output, OutputId, ProfileId, Status, Volume};
use otonari_sonos::Speaker;
use otonari_spotify::Spotify;
use tokio::sync::{Mutex as Gate, OwnedMutexGuard};
use tokio::time::{Instant, sleep, timeout};

use crate::engine::{Shared, lock};
use crate::{EngineError, Settings, connect};

const REGROUPING: Duration = Duration::from_millis(50);
const LONGEST_REGROUPING: Duration = Duration::from_secs(3);
const ATTEMPTS: usize = 5;
const BUSY: EngineError = EngineError::Unsupported("the rooms are being grouped, try again");
/// How long Spotify may still tell what a device did before.
const LAG: Duration = Duration::from_secs(3);

#[derive(Debug, Default)]
pub struct Limits {
    /// One for each group, by its leader, and for each device. Held from checking a limit until the
    /// volume, group or music it was checked for is in place.
    gates: Mutex<BTreeMap<OutputId, Arc<Gate<()>>>>,
    /// The accounts whose music is being added to a group's queue right now, by its leader.
    adding: Mutex<BTreeMap<DeviceId, Vec<u32>>>,
    played: Mutex<BTreeMap<DeviceId, Played>>,
}

/// Who had Otonari play on a Connect device last.
#[derive(Debug)]
struct Played {
    profile: ProfileId,
    since: Instant,
}

/// Rooms that play together, as the speakers see it.
#[derive(Debug)]
pub struct Group {
    pub leader: DeviceId,
    pub speaker: Speaker,
    rooms: Vec<DeviceId>,
    /// Held until the music it was checked for plays.
    _gates: Gates,
}

impl Group {
    pub fn is_one_room(&self) -> bool {
        self.rooms.len() == 1
    }
}

/// Whoever holds these is the only one to regroup these rooms or to check their limits.
type Gates = Vec<OwnedMutexGuard<()>>;

/// Music from `account` is on its way to the queue of `leader` until this is dropped.
pub struct Adding<'a> {
    limits: &'a Limits,
    leader: DeviceId,
    account: u32,
}

impl Drop for Adding<'_> {
    fn drop(&mut self) {
        let mut adding = lock(&self.limits.adding);
        if let Some(accounts) = adding.get_mut(&self.leader)
            && let Some(position) = accounts.iter().position(|one| *one == self.account)
        {
            accounts.remove(position);
        }
    }
}

impl Limits {
    async fn enter(&self, output: OutputId) -> OwnedMutexGuard<()> {
        let gate = lock(&self.gates).entry(output).or_default().clone();
        gate.lock_owned().await
    }

    fn add(&self, leader: &DeviceId, account: u32) -> Adding<'_> {
        let mut adding = lock(&self.adding);
        adding.entry(leader.clone()).or_default().push(account);
        Adding {
            limits: self,
            leader: leader.clone(),
            account,
        }
    }

    fn being_added(&self, leader: &DeviceId) -> Vec<u32> {
        lock(&self.adding).get(leader).cloned().unwrap_or_default()
    }
}

/// The lowest limit among the owner of `output` and `people`.
fn limit<'a>(
    settings: &'a Settings,
    output: &OutputId,
    people: impl IntoIterator<Item = &'a ProfileId>,
) -> Option<Volume> {
    let owner = settings.rooms.get(output);
    let people = owner.into_iter().chain(people);
    people
        .filter_map(|id| settings.person(id)?.volume_cap)
        .min()
}

impl Shared {
    fn lowest_limit(&self) -> Option<Volume> {
        let settings = self.settings();
        let limits = settings.people.iter().filter_map(|one| one.volume_cap);
        limits.min()
    }

    pub async fn group_of(&self, room: &DeviceId) -> Result<Group, EngineError> {
        let rooms = self.speaker(room)?.rooms().await?;
        let leader = rooms.iter().find(|one| one.uuid == *room);
        let leader = leader.map_or_else(|| room.clone(), |one| one.coordinator.clone());
        Ok(Group {
            speaker: self.speaker(&leader)?,
            rooms: rooms
                .into_iter()
                .filter(|one| one.coordinator == leader)
                .map(|one| one.uuid)
                .collect(),
            leader,
            _gates: Gates::new(),
        })
    }

    /// The groups of `rooms`, once nobody else is busy with them.
    async fn enter<const N: usize>(
        &self,
        rooms: [&DeviceId; N],
    ) -> Result<([Group; N], Gates), EngineError> {
        let mut leaders = BTreeSet::new();
        for room in rooms {
            leaders.insert(self.group_of(room).await?.leader);
        }
        for _ in 0..ATTEMPTS {
            // Always in the same order, so that two commands never wait for each other.
            let mut gates = Gates::new();
            for leader in &leaders {
                gates.push(self.limits.enter(OutputId::Sonos(leader.clone())).await);
            }
            let mut groups = Vec::new();
            for room in rooms {
                groups.push(self.group_of(room).await?);
            }
            let now: BTreeSet<_> = groups.iter().map(|group| group.leader.clone()).collect();
            if now.is_subset(&leaders)
                && let Ok(groups) = groups.try_into()
            {
                return Ok((groups, gates));
            }
            leaders = now;
        }
        Err(BUSY)
    }

    /// The group of `room`, with nobody else busy with any of its rooms until the result is dropped.
    pub async fn whole_group(&self, room: &DeviceId) -> Result<Group, EngineError> {
        let mut group = self.group_of(room).await?;
        for _ in 0..ATTEMPTS {
            let known: BTreeSet<_> = group.rooms.iter().chain([&group.leader]).cloned().collect();
            let mut gates = Gates::new();
            for room in &known {
                gates.push(self.limits.enter(OutputId::Sonos(room.clone())).await);
            }
            group = self.group_of(room).await?;
            if known.contains(&group.leader) && group.rooms.iter().all(|one| known.contains(one)) {
                return Ok(Group {
                    _gates: gates,
                    ..group
                });
            }
        }
        Err(BUSY)
    }

    /// Everybody whose music can be heard from `group` without another command.
    async fn accounts_in(&self, group: &Group, queued: bool) -> Result<BTreeSet<u32>, EngineError> {
        let mut accounts = group.speaker.accounts(queued).await?;
        accounts.extend(self.limits.being_added(&group.leader));
        Ok(accounts)
    }

    fn room_limit(&self, room: &DeviceId, accounts: &BTreeSet<u32>) -> Option<Volume> {
        let settings = self.settings();
        let people = accounts.iter().filter_map(|sn| settings.by_serial(*sn));
        limit(&settings, &OutputId::Sonos(room.clone()), people)
    }

    /// Turns down those of `rooms` that are louder than allowed with music from `accounts`.
    async fn turn_down(
        &self,
        rooms: &[DeviceId],
        accounts: &BTreeSet<u32>,
    ) -> Result<(), EngineError> {
        for room in rooms {
            if let Some(limit) = self.room_limit(room, accounts) {
                let speaker = self.speaker(room)?;
                if speaker.volume().await? > limit {
                    speaker.set_volume(limit).await?;
                }
            }
        }
        Ok(())
    }

    /// To be called before anything can be heard from the group of `room`. With `queued`, also
    /// before it changes to its queue. Nobody else changes the volumes or the group until the result
    /// is dropped.
    pub async fn ready_group(&self, room: &DeviceId, queued: bool) -> Result<Group, EngineError> {
        if self.lowest_limit().is_none() {
            return self.group_of(room).await;
        }
        let ([group], gates) = self.enter([room]).await?;
        let accounts = self.accounts_in(&group, queued).await?;
        self.turn_down(&group.rooms, &accounts).await?;
        Ok(Group {
            _gates: gates,
            ..group
        })
    }

    /// Turns down whatever is louder than allowed, after a limit has changed.
    pub async fn apply_limits(&self) -> Result<(), EngineError> {
        if self.lowest_limit().is_none() {
            return Ok(());
        }
        let outputs: Vec<_> = self.state().outputs().values().cloned().collect();
        let leaders = outputs.iter().filter(|output| output.follows.is_none());
        let done = join_all(leaders.map(|output| self.apply_limit(output))).await;
        done.into_iter().collect()
    }

    async fn apply_limit(&self, output: &Output) -> Result<(), EngineError> {
        match &output.id {
            OutputId::Sonos(room) => self.ready_group(room, false).await.map(drop),
            OutputId::Connect(device) => {
                // Without an account there is nobody to turn it down for.
                let Ok(profile) = self.connect_user(output, device) else {
                    return Ok(());
                };
                let spotify = self.spotify(&profile)?;
                let _gate = self.enter_device(device).await;
                let is_quiet = match self.device_limit(device, &profile) {
                    Some(limit) => self.turn_down_device(&spotify, device, limit).await,
                    None => true,
                };
                let may_sound = matches!(output.playback.status, Status::Playing | Status::Stalled);
                if is_quiet || !may_sound {
                    Ok(())
                } else {
                    Err(EngineError::TooLoud(output.name.clone()))
                }
            }
            OutputId::Local => self.apply_limit_here().await,
        }
    }

    /// To be called before music from `account` is added to the queue of `room`, or replaces it.
    pub async fn ready_group_for(
        &self,
        room: &DeviceId,
        account: u32,
        replaces: bool,
    ) -> Result<(Group, Adding<'_>), EngineError> {
        let ([group], _gates) = self.enter([room]).await?;
        let adding = self.limits.add(&group.leader, account);
        if self.lowest_limit().is_some() {
            let accounts = if replaces {
                self.limits.being_added(&group.leader).into_iter().collect()
            } else {
                self.accounts_in(&group, false).await?
            };
            self.turn_down(&group.rooms, &accounts).await?;
        }
        Ok((group, adding))
    }

    pub async fn set_room_volume(
        &self,
        room: &DeviceId,
        volume: Volume,
    ) -> Result<(), EngineError> {
        let speaker = self.speaker(room)?;
        if self.lowest_limit().is_none_or(|lowest| volume <= lowest) {
            return Ok(speaker.set_volume(volume).await?);
        }
        let ([group], _gates) = self.enter([room]).await?;
        let accounts = self.accounts_in(&group, false).await?;
        let volume = volume.capped(self.room_limit(room, &accounts));
        Ok(speaker.set_volume(volume).await?)
    }

    /// Makes `room` follow the group `leader` is in.
    pub async fn join_group(&self, room: &DeviceId, leader: &DeviceId) -> Result<(), EngineError> {
        let ([_, group], _gates) = self.enter([room, leader]).await?;
        if group.rooms.contains(room) {
            return Ok(());
        }
        let speaker = self.speaker(room)?;
        if self.lowest_limit().is_some() {
            let accounts = self.accounts_in(&group, false).await?;
            self.turn_down(std::slice::from_ref(room), &accounts)
                .await?;
        }
        speaker.join(&group.leader).await?;
        // The next command must see the new group.
        let joined = async {
            while self.group_of(room).await?.leader != group.leader {
                sleep(REGROUPING).await;
            }
            Ok::<(), EngineError>(())
        };
        match timeout(LONGEST_REGROUPING, joined).await {
            Ok(result) => result,
            Err(_) => Err(EngineError::Unsupported("the room did not join the group")),
        }
    }

    /// Nobody else checks the limit of `device` until the result is dropped.
    pub async fn enter_device(&self, device: &DeviceId) -> OwnedMutexGuard<()> {
        self.limits.enter(OutputId::Connect(device.clone())).await
    }

    /// Nobody else checks the limit of this computer until the result is dropped.
    pub async fn enter_local(&self) -> OwnedMutexGuard<()> {
        self.limits.enter(OutputId::Local).await
    }

    /// The limit for music from `listener` on this computer.
    pub fn limit_here(&self, listener: Option<&ProfileId>) -> Option<Volume> {
        limit(&self.settings(), &OutputId::Local, listener)
    }

    pub fn played_on(&self, device: &DeviceId, profile: ProfileId) {
        let since = Instant::now();
        lock(&self.limits.played).insert(device.clone(), Played { profile, since });
    }

    pub fn last_player(&self, device: &DeviceId) -> Option<ProfileId> {
        let played = lock(&self.limits.played);
        played.get(device).map(|played| played.profile.clone())
    }

    /// Takes note of what Spotify answered at `asked`: `profile` plays on `device`. Somebody may
    /// have taken it over from another app.
    pub fn found_playing(&self, device: &DeviceId, profile: &ProfileId, asked: Instant) {
        lock(&self.limits.played).retain(|one, played| {
            one != device || played.profile == *profile || asked < played.since + LAG
        });
    }

    /// The limit for music from `profile` on `device`, also with what plays there until then.
    pub fn device_limit(&self, device: &DeviceId, profile: &ProfileId) -> Option<Volume> {
        let last = self.last_player(device);
        self.device_limit_for(device, last.iter().chain([profile]))
    }

    pub fn device_limit_for<'a>(
        &self,
        device: &DeviceId,
        people: impl IntoIterator<Item = &'a ProfileId>,
    ) -> Option<Volume> {
        let settings = self.settings();
        let people: Vec<_> = people.into_iter().cloned().collect();
        limit(&settings, &OutputId::Connect(device.clone()), &people)
    }

    /// Turns `device` down if it is louder than `limit`. Tells whether it is quiet now: a device
    /// that sleeps refuses until it plays.
    pub async fn turn_down_device(
        &self,
        spotify: &Spotify,
        device: &DeviceId,
        limit: Volume,
    ) -> bool {
        let id = OutputId::Connect(device.clone());
        let volume = if let Ok(devices) = spotify.devices().await {
            let mut devices = devices.iter();
            if devices.any(|one| one.id == id && one.volume <= limit) {
                return true;
            }
            limit
        } else {
            // It may be quiet already, and must not get louder.
            let known = self.state().outputs().get(&id).map(|one| one.volume);
            known.map_or(limit, |known| known.min(limit))
        };
        spotify.set_volume(device, volume).await.is_ok()
    }

    /// For a device that could not be turned down before it played. Stops it if it still refuses.
    pub async fn turn_down_or_pause(
        &self,
        spotify: &Spotify,
        device: &DeviceId,
        limit: Volume,
        name: &str,
    ) -> Result<(), EngineError> {
        sleep(connect::SETTLE).await;
        if self.turn_down_device(spotify, device, limit).await {
            return Ok(());
        }
        if let Err(error) = spotify.pause(device).await {
            tracing::warn!(
                error = &error as &dyn std::error::Error,
                "cannot pause a device that is too loud"
            );
        }
        Err(EngineError::TooLoud(name.to_owned()))
    }
}
