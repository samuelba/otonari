//! Carries out commands.

use std::collections::VecDeque;
use std::future::Future;
use std::sync::Arc;

use otonari_core::{
    Action, Command, DeviceId, Event, MediaKind, MediaList, MediaUri, Output, OutputId, PlayMode,
    ProfileId, Queue, Volume, Within,
};
use otonari_sonos::monitor::Changed;
use otonari_sonos::transport::Mode;
use otonari_sonos::{Account, Cue, Enqueue, Music, Speaker, SpeakerError};
use otonari_spotify::{Spotify, SpotifyError, Start};

use crate::EngineError;
use crate::engine::{Engine, Shared, lock, now_ms};
use crate::limit::Group;
use crate::pace::Seat;
use crate::settings::Person;
use crate::start::{Start as Preparing, Turn};

/// The most tracks that come out of albums and playlists.
const MAX_TRACKS: usize = 500;
/// A speaker needs about 7 ms for each track of a list before it plays, so 5 tracks are faster than a
/// longer list.
const MAX_WHOLE: u32 = 100;
/// Connect queues one track per request, and requests are counted.
const MAX_CONNECT_QUEUE: usize = 20;
/// Sonos leaves out songs of a list that it cannot get, so the next one may not be enough.
const SKIP_ATTEMPTS: usize = 3;
pub const NO_CROSSFADE: &str =
    "Spotify does not let other apps change the crossfade of this device";
const NO_QUEUE: &str = "Spotify does not let other apps change the queue of this device";

/// What can be heard on a Connect device.
enum Sound<'a> {
    Resume(Preparing),
    Next,
    Previous,
    Start(Start<'a>, Preparing),
    Queue(&'a [MediaUri]),
}

/// Music that is to play now in a room, and in the one that leads it.
struct RoomCue<'a> {
    shared: &'a Shared,
    leader: &'a DeviceId,
    /// Until it plays.
    preparing: Option<Preparing>,
    turn: Turn,
    /// Once it plays, and until other music is in the queue.
    list: Option<Turn>,
}

impl RoomCue<'_> {
    fn also(&self) -> Self {
        Self {
            preparing: self.preparing.as_ref().map(Preparing::also),
            turn: self.turn.clone(),
            list: None,
            ..*self
        }
    }
}

impl Cue for RoomCue<'_> {
    fn is_wanted(&self) -> bool {
        self.preparing.as_ref().is_none_or(Preparing::is_wanted) && !self.is_replaced()
    }

    fn is_replaced(&self) -> bool {
        self.turn.is_over()
    }

    /// It plays long before the last track is added.
    fn started(&mut self) {
        self.preparing = None;
        let output = OutputId::Sonos(self.leader.clone());
        self.list = Some(self.shared.starts.take_queue(&output));
        self.shared.has_changed(Changed::Room(self.leader.clone()));
    }
}

impl Sound<'_> {
    /// Tells whether it was made: somebody may have paused it meanwhile.
    async fn make(self, spotify: &Spotify, device: &DeviceId) -> Result<bool, SpotifyError> {
        match self {
            Self::Resume(preparing) => {
                let resume = spotify.resume(device);
                return unless_paused(&preparing, spotify, device, resume).await;
            }
            Self::Start(start, preparing) => {
                let start = spotify.start(device, start);
                return unless_paused(&preparing, spotify, device, start).await;
            }
            Self::Next => spotify.next(device).await,
            Self::Previous => spotify.previous(device).await,
            Self::Queue(tracks) => {
                for track in tracks {
                    spotify.enqueue(device, track).await?;
                }
                Ok(())
            }
        }
        .map(|()| true)
    }
}

fn starts_music(action: &Action) -> bool {
    match action {
        Action::Play { mode, .. } => *mode == PlayMode::Now,
        Action::Resume | Action::Next | Action::Previous | Action::PlayFromQueue { .. } => true,
        _ => false,
    }
}

async fn unless_paused(
    preparing: &Preparing,
    spotify: &Spotify,
    device: &DeviceId,
    start: impl Future<Output = Result<(), SpotifyError>>,
) -> Result<bool, SpotifyError> {
    if !preparing.is_wanted() {
        return Ok(false);
    }
    start.await?;
    if !preparing.is_wanted()
        && let Err(error) = spotify.pause(device).await
    {
        // Refused when the pause itself came just in time.
        let error = &error as &dyn std::error::Error;
        tracing::debug!(error, "could not pause what has just started");
    }
    Ok(true)
}

impl Engine {
    /// Carries out `command`, also when nobody waits for the result any more: half of it could leave
    /// a device too loud.
    pub async fn execute(&self, command: &Command) -> Result<(), EngineError> {
        let (shared, command) = (self.shared.clone(), command.clone());
        let done = tokio::spawn(async move { shared.carry_out(&command).await });
        done.await
            .unwrap_or(Err(EngineError::Unsupported("Otonari is closing")))
    }

    /// What the group of `output` plays next.
    pub async fn queue(&self, output: &OutputId) -> Result<Queue, EngineError> {
        let leader = self.shared.leader(output)?;
        match &leader.id {
            OutputId::Sonos(room) => {
                let coming = self.shared.growing.left(&leader.id);
                let queue = self.shared.speaker(room)?.list_queue().await?;
                Ok(Queue { coming, ..queue })
            }
            OutputId::Local => self.shared.queue_here(),
            OutputId::Connect(_) => Err(EngineError::Unsupported(NO_QUEUE)),
        }
    }
}

impl Shared {
    async fn carry_out(self: &Arc<Self>, command: &Command) -> Result<(), EngineError> {
        let output = self.output(command.output())?;
        match &output.id {
            OutputId::Sonos(room) => {
                let (leader, start_ms) = (self.leader(&output.id)?.id, now_ms());
                let result = self.on_sonos(&output, room, command.action()).await;
                if result.is_ok() && starts_music(command.action()) {
                    self.forget_trouble(&leader, start_ms);
                }
                self.look_after(command.action(), room);
                result
            }
            OutputId::Connect(device) => {
                let result = self.on_connect(&output, device, command.action()).await;
                if result.is_ok() {
                    self.foresee_connect(&output, device, command.action());
                }
                self.look.notify_one();
                result
            }
            OutputId::Local => {
                let result = self.on_local(command.action()).await;
                self.tell_here(true);
                result
            }
        }
    }

    /// Has everything asked about that `action` in `room` may have changed.
    fn look_after(&self, action: &Action, room: &DeviceId) {
        match action {
            Action::SetVolume { .. } | Action::SetMuted { .. } => {
                self.has_changed(Changed::Volume(room.clone()));
            }
            Action::Join { .. } | Action::Leave => {
                self.has_changed(Changed::Groups);
                self.has_changed(Changed::Room(room.clone()));
            }
            _ => {
                let leader = self.leader(&OutputId::Sonos(room.clone()));
                if let Ok(OutputId::Sonos(leader)) = leader.map(|leader| leader.id) {
                    self.has_changed(Changed::Room(leader));
                }
            }
        }
    }

    fn output(&self, id: &OutputId) -> Result<Output, EngineError> {
        let output = self.state().outputs().get(id).cloned();
        output.ok_or_else(|| EngineError::UnknownOutput(id.clone()))
    }

    pub fn leader(&self, id: &OutputId) -> Result<Output, EngineError> {
        let leader = self.state().leader(id).cloned();
        leader.ok_or_else(|| EngineError::UnknownOutput(id.clone()))
    }

    async fn on_sonos(
        self: &Arc<Self>,
        output: &Output,
        room: &DeviceId,
        action: &Action,
    ) -> Result<(), EngineError> {
        let speaker = self.speaker(room)?;
        let leader = self.leader(&output.id)?;
        let OutputId::Sonos(leader_id) = &leader.id else {
            return Err(EngineError::UnknownOutput(leader.id));
        };
        // A group plays what its leader plays. Volume and grouping belong to the room itself.
        let group = self.speaker(leader_id)?;
        let (shuffle, repeat) = (leader.playback.shuffle, leader.playback.repeat);
        match action {
            Action::Play {
                media,
                profile,
                mode,
                within,
            } => {
                let profile = profile.as_ref();
                if *mode == PlayMode::Now {
                    let cue = RoomCue {
                        shared: self,
                        leader: leader_id,
                        preparing: Some(self.starts.begin(&leader.id)),
                        turn: self.starts.take_turn(&leader.id),
                        list: None,
                    };
                    self.play_on_sonos(room, media, within.as_ref(), profile, cue)
                        .await?;
                } else {
                    self.queue_on_sonos(room, media, profile, *mode).await?;
                }
            }
            Action::Resume => {
                let preparing = self.starts.begin(&leader.id);
                let group = self.ready_group(room, false).await?;
                if preparing.is_wanted() {
                    group.speaker.resume().await?;
                }
                if !preparing.is_wanted() {
                    group.speaker.stay_paused().await?;
                }
            }
            Action::Next => {
                let group = self.ready_group(room, false).await?;
                self.next_on_sonos(&group).await?;
            }
            Action::Previous => {
                let group = self.ready_group(room, false).await?;
                group.speaker.previous().await?;
            }
            Action::Pause => {
                self.starts.pause(&leader.id);
                group.stay_paused().await?;
            }
            Action::Seek { position_ms } => group.seek(*position_ms).await?,
            Action::SetVolume { volume } => self.set_room_volume(room, *volume).await?,
            Action::SetMuted { muted } => {
                let _group = if *muted {
                    None
                } else {
                    Some(self.ready_group(room, false).await?)
                };
                speaker.set_muted(*muted).await?;
            }
            &Action::SetShuffle { shuffle } => group.set_mode(Mode { shuffle, repeat }).await?,
            &Action::SetRepeat { repeat } => group.set_mode(Mode { shuffle, repeat }).await?,
            &Action::SetCrossfade { crossfade } => group.set_crossfade(crossfade).await?,
            Action::Join { leader } => {
                let OutputId::Sonos(leader) = leader else {
                    return Err(EngineError::Unsupported("only Sonos rooms can be grouped"));
                };
                self.join_group(room, leader).await?;
            }
            Action::Leave => self.leave_group(room).await?,
            Action::StartSleepTimer { minutes } => {
                group.set_sleep_timer(Some(minutes.get())).await?;
            }
            Action::CancelSleepTimer => group.set_sleep_timer(None).await?,
            Action::PlayFromQueue { position, version } => {
                let preparing = self.starts.begin(&leader.id);
                let group = self.ready_group(room, true).await?;
                let (leader, position) = (&group.leader, position.get());
                let speaker = &group.speaker;
                speaker.play_from_queue(leader, position, *version).await?;
                if !preparing.is_wanted() {
                    speaker.stay_paused().await?;
                }
            }
            Action::RemoveFromQueue { .. } | Action::MoveInQueue { .. } | Action::ClearQueue => {
                change_queue(&group, action).await?;
            }
        }
        Ok(())
    }

    /// Somebody who skips fast can be ahead of a list that is still being added.
    async fn next_on_sonos(&self, group: &Group) -> Result<(), EngineError> {
        let leader = OutputId::Sonos(group.leader.clone());
        for _ in 0..SKIP_ATTEMPTS {
            let left = self.growing.left(&leader);
            match group.speaker.next().await {
                Err(SpeakerError::EndOfQueue) if self.growing.hurry(&leader, left).await => {}
                done => return Ok(done?),
            }
        }
        Ok(group.speaker.next().await?)
    }

    async fn leave_group(&self, room: &DeviceId) -> Result<(), EngineError> {
        let group = self.whole_group(room).await?;
        // A room that leaves goes quiet, also when it was alone.
        if group.is_one_room() {
            return Ok(());
        }
        // A list that is still being added follows the music.
        let follow = |heir: Option<&DeviceId>| {
            let seat = heir.and_then(|heir| self.seat(heir));
            self.growing.follow(&OutputId::Sonos(room.clone()), seat);
        };
        Ok(self.speaker(room)?.leave(follow).await?)
    }

    /// Ends whatever was being added to the queue of `leader`.
    fn seat(&self, leader: &DeviceId) -> Option<Seat> {
        let output = OutputId::Sonos(leader.clone());
        let Ok(speaker) = self.speaker(leader) else {
            tracing::warn!(%output, "the music went on in an unknown room");
            return None;
        };
        Some(Seat {
            speaker,
            turn: self.starts.take_queue(&output),
            output,
        })
    }

    async fn play_on_sonos(
        self: &Arc<Self>,
        room: &DeviceId,
        media: &MediaList,
        within: Option<&Within>,
        profile: Option<&ProfileId>,
        cue: RoomCue<'_>,
    ) -> Result<(), EngineError> {
        let group = self.group_of(room).await?;
        let (person, account) = self.sonos_account(profile, [room, &group.leader])?;
        // What was chosen shows at once, and an older speaker is much faster while nothing plays.
        let was_playing = group.speaker.pause().await.is_ok();
        let wish = cue.also();
        let done = self
            .start_on_sonos(room, media, within, &person, &account, cue)
            .await;
        if done.is_err()
            && was_playing
            && wish.is_wanted()
            && let Err(error) = group.speaker.resume().await
        {
            let error = &error as &dyn std::error::Error;
            tracing::warn!(error, "the music before could not go on");
        }
        done
    }

    async fn start_on_sonos(
        self: &Arc<Self>,
        room: &DeviceId,
        media: &MediaList,
        within: Option<&Within>,
        person: &Person,
        account: &Account,
        cue: RoomCue<'_>,
    ) -> Result<(), EngineError> {
        let media = self.expand_for_sonos(media, person, account).await?;
        let (group, _adding) = self.ready_group_for(room, account.serial, true).await?;
        let (leader, speaker) = (&group.leader, &group.speaker);
        // The rooms may have been grouped differently since.
        let mut cue = RoomCue { leader, ..cue };
        let is_quick = |within: &&Within| {
            let kind = within.of.kind();
            matches!(kind, MediaKind::Album | MediaKind::Playlist) && within.length <= MAX_WHOLE
        };
        if let Some(Within { of, position, .. }) = within.filter(is_quick) {
            let music = Music::Within {
                whole: of,
                position: *position,
                track: &media.as_slice()[0],
            };
            match speaker.play(leader, music, account, &mut cue).await {
                Ok(_) => return Ok(()),
                Err(error @ SpeakerError::Unreachable(_)) => return Err(error.into()),
                Err(error) => {
                    let error = &error as &dyn std::error::Error;
                    tracing::debug!(error, "adds the tracks of a list instead of the list");
                }
            }
        }
        let music = Music::List(&media);
        let rest = speaker.play(leader, music, account, &mut cue).await?;
        if let Some((rest, list)) = rest.zip(cue.list) {
            let seat = Seat {
                output: OutputId::Sonos(leader.clone()),
                speaker: speaker.clone(),
                turn: list,
            };
            let progress = self.growing.begin(seat, rest.len());
            let adding = self.pace.add(rest, progress);
            let shared = Arc::downgrade(self);
            tokio::spawn(async move {
                let output = adding.await;
                if let Some((shared, output)) = shared.upgrade().zip(output) {
                    shared.publish(|_| vec![Event::QueueChanged { output }]);
                }
            });
        }
        Ok(())
    }

    async fn queue_on_sonos(
        &self,
        room: &DeviceId,
        media: &MediaList,
        profile: Option<&ProfileId>,
        mode: PlayMode,
    ) -> Result<(), EngineError> {
        let leader = self.group_of(room).await?.leader;
        let (person, account) = self.sonos_account(profile, [room, &leader])?;
        let media = self.expand_for_sonos(media, &person, &account).await?;
        let (group, _adding) = self.ready_group_for(room, account.serial, false).await?;
        group.speaker.enqueue(&media, &account, mode).await?;
        Ok(())
    }

    async fn expand_for_sonos(
        &self,
        media: &MediaList,
        person: &Person,
        account: &Account,
    ) -> Result<MediaList, EngineError> {
        let whole = |kind| kind != MediaKind::Artist;
        let media = self.expand(media, &person.id, whole).await?;
        for media in media.as_slice() {
            Enqueue::new(media, account).map_err(SpeakerError::from)?;
        }
        Ok(media)
    }

    fn sonos_account(
        &self,
        profile: Option<&ProfileId>,
        rooms: [&DeviceId; 2],
    ) -> Result<(Person, Account), EngineError> {
        let person = self.sonos_person(profile, rooms)?;
        match person.sonos.clone() {
            Some(account) => Ok((person, account)),
            None => Err(EngineError::NotInSonos(person.name)),
        }
    }

    /// Whose account to use: who was asked for, whom the room or else its group belongs to, or the
    /// only one there is. Never a guess between several people.
    fn sonos_person(
        &self,
        wanted: Option<&ProfileId>,
        rooms: [&DeviceId; 2],
    ) -> Result<Person, EngineError> {
        let settings = self.settings();
        let owner = |room: &DeviceId| settings.rooms.get(&OutputId::Sonos(room.clone()));
        if let Some(id) = wanted.or_else(|| rooms.into_iter().find_map(owner)) {
            let person = settings.person(id).cloned();
            return person.ok_or_else(|| EngineError::UnknownProfile(id.clone()));
        }
        let linked = |person: &&Person| person.sonos.is_some();
        let mut linked = settings.people.iter().filter(linked);
        match (linked.next(), linked.next()) {
            (Some(only), None) => Ok(only.clone()),
            _ => Err(EngineError::NoProfile),
        }
    }

    async fn on_connect(
        self: &Arc<Self>,
        output: &Output,
        device: &DeviceId,
        action: &Action,
    ) -> Result<(), EngineError> {
        if let Action::Play {
            media,
            profile,
            mode,
            ..
        } = action
        {
            let preparing = (*mode == PlayMode::Now).then(|| self.starts.begin(&output.id));
            let wanted = profile.clone();
            let profile = self.connect_profile(output, device, wanted)?;
            return self
                .play_on_connect(output, device, media, &profile, preparing)
                .await;
        }
        let is_starting = *action == Action::Pause && self.starts.pause(&output.id);
        let profile = match self.connect_user(output, device) {
            // It has not become clear yet who will play there.
            Err(_) if is_starting => return Ok(()),
            found => found?,
        };
        let spotify = self.spotify(&profile)?;
        let failed = |error| self.failed(&profile, &spotify, error);
        let sound = match action {
            Action::Resume => Some(Sound::Resume(self.starts.begin(&output.id))),
            Action::Next => Some(Sound::Next),
            Action::Previous => Some(Sound::Previous),
            _ => None,
        };
        if let Some(sound) = sound {
            let _gate = self.enter_device(device).await;
            let limit = self.device_limit(device, &profile);
            return self
                .make_sound(output, device, &profile, &spotify, limit, sound)
                .await;
        }
        match action {
            Action::SetVolume { volume } => {
                let _gate = self.enter_device(device).await;
                let volume = volume.capped(self.device_limit(device, &profile));
                spotify.set_volume(device, volume).await.map_err(failed)
            }
            Action::Pause => match spotify.pause(device).await {
                // Nothing plays yet, and what is being prepared is no longer wanted.
                Err(SpotifyError::Refused { .. } | SpotifyError::Down(_)) if is_starting => Ok(()),
                paused => paused.map_err(failed),
            },
            Action::Seek { position_ms } => {
                let position = *position_ms;
                spotify.seek(device, position).await.map_err(failed)
            }
            Action::SetShuffle { shuffle } => {
                let shuffle = *shuffle;
                spotify.set_shuffle(device, shuffle).await.map_err(failed)
            }
            Action::SetRepeat { repeat } => {
                let repeat = *repeat;
                spotify.set_repeat(device, repeat).await.map_err(failed)
            }
            Action::StartSleepTimer { minutes } => {
                let (shared, device) = (Arc::downgrade(self), device.clone());
                let owner = profile.clone();
                self.start_sleep_timer(&output.id, Some(profile.clone()), *minutes, async move {
                    if let Some(shared) = shared.upgrade() {
                        shared.sleep_on(&device, &owner).await;
                    }
                });
                Ok(())
            }
            Action::CancelSleepTimer => {
                self.cancel_sleep_timer(&output.id);
                Ok(())
            }
            Action::SetCrossfade { .. } => Err(EngineError::Unsupported(NO_CROSSFADE)),
            Action::SetMuted { .. } => Err(EngineError::Unsupported("this device cannot be muted")),
            Action::Join { .. } | Action::Leave => {
                Err(EngineError::Unsupported("only Sonos rooms can be grouped"))
            }
            Action::PlayFromQueue { .. }
            | Action::RemoveFromQueue { .. }
            | Action::MoveInQueue { .. }
            | Action::ClearQueue => Err(EngineError::Unsupported(NO_QUEUE)),
            Action::Play { .. } | Action::Resume | Action::Next | Action::Previous => Ok(()),
        }
    }

    /// Pauses `device` if `profile` is still logged in.
    async fn sleep_on(&self, device: &DeviceId, profile: &ProfileId) {
        let Ok(spotify) = self.spotify(profile) else {
            return;
        };
        if let Err(error) = spotify.pause(device).await {
            let error = &error as &dyn std::error::Error;
            tracing::warn!(error, "the sleep timer could not pause a device");
        }
        self.look.notify_one();
    }

    /// The account to control what plays on `device` with: who plays there, its owner, or the only
    /// one that is logged in there.
    pub fn connect_user(
        &self,
        output: &Output,
        device: &DeviceId,
    ) -> Result<ProfileId, EngineError> {
        let owner = self.settings().rooms.get(&output.id).cloned();
        let last = self.last_player(device);
        let candidates = [last, output.playback.profile.clone(), owner];
        let found = {
            let devices = lock(&self.devices);
            let present = devices.get(device).map_or(&[][..], Vec::as_slice);
            let mut candidates = candidates.into_iter().flatten();
            candidates.find(|one| present.contains(one))
        };
        match found {
            Some(profile) => Ok(profile),
            None => self.only_account(output, device),
        }
    }

    fn only_account(&self, output: &Output, device: &DeviceId) -> Result<ProfileId, EngineError> {
        match lock(&self.devices).get(device).map(Vec::as_slice) {
            Some([only]) => Ok(only.clone()),
            None | Some([]) => Err(EngineError::UnknownOutput(output.id.clone())),
            Some(_) => Err(EngineError::NoProfile),
        }
    }

    /// Whose account to play from on `device`: `wanted`, its owner, or the only one that is logged in
    /// there. Any other account cannot see the device.
    pub fn connect_profile(
        &self,
        output: &Output,
        device: &DeviceId,
        wanted: Option<ProfileId>,
    ) -> Result<ProfileId, EngineError> {
        let owner = || self.settings().rooms.get(&output.id).cloned();
        let Some(wanted) = wanted.or_else(owner) else {
            return self.only_account(output, device);
        };
        let devices = lock(&self.devices);
        let present = devices.get(device).map_or(&[][..], Vec::as_slice);
        if !present.contains(&wanted) {
            return Err(EngineError::Unsupported(
                "this device is not logged in to that Spotify account",
            ));
        }
        Ok(wanted)
    }

    async fn play_on_connect(
        &self,
        output: &Output,
        device: &DeviceId,
        media: &MediaList,
        profile: &ProfileId,
        preparing: Option<Preparing>,
    ) -> Result<(), EngineError> {
        let plays_now = preparing.is_some();
        let playable = |kind| matches!(kind, MediaKind::Track | MediaKind::Episode);
        let whole = match media.as_slice() {
            [one] if plays_now && !playable(one.kind()) => Some(one),
            _ => None,
        };
        let tracks = match whole {
            Some(_) => None,
            None => Some(self.expand(media, profile, playable).await?),
        };
        let tracks = tracks.as_ref().map_or(&[][..], MediaList::as_slice);
        if !plays_now && tracks.len() > MAX_CONNECT_QUEUE {
            return Err(EngineError::Unsupported(
                "this device takes at most 20 tracks for its queue",
            ));
        }
        let spotify = self.spotify(profile)?;
        let _gate = self.enter_device(device).await;
        let (limit, sound) = if let Some(preparing) = preparing {
            // What played before is replaced, so its limit does not count.
            let limit = self.device_limit_for(device, [profile]);
            let start = whole.map_or(Start::Tracks(tracks), Start::Collection);
            (limit, Sound::Start(start, preparing))
        } else {
            (self.device_limit(device, profile), Sound::Queue(tracks))
        };
        self.make_sound(output, device, profile, &spotify, limit, sound)
            .await
    }

    /// Lets `device` be heard, no louder than `limit`.
    async fn make_sound(
        &self,
        output: &Output,
        device: &DeviceId,
        profile: &ProfileId,
        spotify: &Spotify,
        limit: Option<Volume>,
        sound: Sound<'_>,
    ) -> Result<(), EngineError> {
        let too_loud = match limit {
            Some(limit) if !self.turn_down_device(spotify, device, limit).await => Some(limit),
            _ => None,
        };
        let starts = matches!(sound, Sound::Start(..));
        let done = sound.make(spotify, device).await;
        if starts && matches!(done, Ok(true)) {
            self.played_on(device, profile.clone());
        }
        // Something may be heard even after an error.
        let quiet = match too_loud {
            Some(limit) => {
                self.turn_down_or_pause(spotify, device, limit, &output.name)
                    .await
            }
            None => Ok(()),
        };
        done.map_err(|error| self.failed(profile, spotify, error))?;
        quiet
    }

    /// Replaces what the output cannot play as a whole with what is inside.
    pub async fn expand(
        &self,
        media: &MediaList,
        profile: &ProfileId,
        whole: impl Fn(MediaKind) -> bool,
    ) -> Result<MediaList, EngineError> {
        let mut found = Vec::new();
        let mut open: VecDeque<_> = media.as_slice().to_vec().into();
        while let Some(uri) = open.pop_front().filter(|_| found.len() < MAX_TRACKS) {
            if whole(uri.kind()) {
                found.push(uri);
                continue;
            }
            let spotify = self.spotify(profile)?;
            let inside = inside(&spotify, &uri).await;
            let inside = inside.map_err(|error| self.failed(profile, &spotify, error))?;
            for uri in inside.into_iter().rev() {
                open.push_front(uri);
            }
        }
        if found.is_empty() {
            return Err(EngineError::Empty);
        }
        Ok(found.try_into()?)
    }
}

async fn inside(spotify: &Spotify, uri: &MediaUri) -> Result<Vec<MediaUri>, SpotifyError> {
    if uri.kind() == MediaKind::Artist {
        let albums = spotify.artist_albums(uri, 0).await?;
        return Ok(albums.items.into_iter().map(|album| album.uri).collect());
    }
    let mut tracks = Vec::new();
    let mut next = Some(0);
    while let Some(offset) = next.filter(|_| tracks.len() < MAX_TRACKS) {
        let page = spotify.tracks(uri, offset).await?;
        tracks.extend(page.items.into_iter().filter_map(|item| item.uri));
        next = page.next;
    }
    Ok(tracks)
}

async fn change_queue(group: &Speaker, action: &Action) -> Result<(), SpeakerError> {
    match action {
        Action::RemoveFromQueue { position, version } => {
            group.remove_from_queue(position.get(), *version).await
        }
        Action::MoveInQueue {
            position,
            before,
            version,
        } => {
            let (position, before) = (position.get(), before.get());
            group.move_in_queue(position, before, *version).await
        }
        Action::ClearQueue => group.clear_queue().await,
        _ => Ok(()),
    }
}
