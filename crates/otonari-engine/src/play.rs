//! Carries out commands.

use std::collections::VecDeque;
use std::sync::Arc;

use otonari_core::{
    Action, Command, DeviceId, MediaKind, MediaList, MediaUri, Output, OutputId, PlayMode,
    ProfileId, Queue, Volume,
};
use otonari_sonos::transport::Mode;
use otonari_sonos::{Enqueue, SpeakerError};
use otonari_spotify::{Spotify, SpotifyError, Start};

use crate::EngineError;
use crate::engine::{Engine, Shared, lock};
use crate::settings::Person;

/// The most tracks that come out of albums and playlists.
const MAX_TRACKS: usize = 500;
/// Connect queues one track per request, and requests are counted.
const MAX_CONNECT_QUEUE: usize = 20;
const NO_QUEUE: &str = "Spotify does not let other apps change the queue of this device";

/// What can be heard on a Connect device.
enum Sound<'a> {
    Resume,
    Next,
    Previous,
    Start(Start<'a>),
    Queue(&'a [MediaUri]),
}

impl Sound<'_> {
    async fn make(self, spotify: &Spotify, device: &DeviceId) -> Result<(), SpotifyError> {
        match self {
            Self::Resume => spotify.resume(device).await,
            Self::Next => spotify.next(device).await,
            Self::Previous => spotify.previous(device).await,
            Self::Start(start) => spotify.start(device, start).await,
            Self::Queue(tracks) => {
                for track in tracks {
                    spotify.enqueue(device, track).await?;
                }
                Ok(())
            }
        }
    }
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
            OutputId::Sonos(room) => Ok(self.shared.speaker(room)?.list_queue().await?),
            _ => Err(EngineError::Unsupported(NO_QUEUE)),
        }
    }
}

impl Shared {
    async fn carry_out(self: &Arc<Self>, command: &Command) -> Result<(), EngineError> {
        let output = self.output(command.output())?;
        match &output.id {
            OutputId::Sonos(room) => self.on_sonos(&output, room, command.action()).await,
            OutputId::Connect(device) => {
                let result = self.on_connect(&output, device, command.action()).await;
                self.look.notify_one();
                result
            }
            OutputId::Local => Err(EngineError::Unsupported(
                "this computer cannot play music yet",
            )),
        }
    }

    fn output(&self, id: &OutputId) -> Result<Output, EngineError> {
        let output = self.state().outputs().get(id).cloned();
        output.ok_or_else(|| EngineError::UnknownOutput(id.clone()))
    }

    fn leader(&self, id: &OutputId) -> Result<Output, EngineError> {
        let leader = self.state().leader(id).cloned();
        leader.ok_or_else(|| EngineError::UnknownOutput(id.clone()))
    }

    async fn on_sonos(
        &self,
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
            } => {
                self.play_on_sonos(room, media, profile.as_ref(), *mode)
                    .await?;
            }
            Action::Resume => {
                let group = self.ready_group(room, false).await?;
                group.speaker.resume().await?;
            }
            Action::Next => {
                let group = self.ready_group(room, false).await?;
                group.speaker.next().await?;
            }
            Action::Previous => {
                let group = self.ready_group(room, false).await?;
                group.speaker.previous().await?;
            }
            Action::Pause => group.pause().await?,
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
            Action::SetShuffle { shuffle } => {
                let shuffle = *shuffle;
                group.set_mode(Mode { shuffle, repeat }).await?;
            }
            Action::SetRepeat { repeat } => {
                let repeat = *repeat;
                group.set_mode(Mode { shuffle, repeat }).await?;
            }
            Action::Join { leader } => {
                let OutputId::Sonos(leader) = leader else {
                    return Err(EngineError::Unsupported("only Sonos rooms can be grouped"));
                };
                self.join_group(room, leader).await?;
            }
            Action::Leave => speaker.leave().await?,
            Action::StartSleepTimer { minutes } => {
                group.set_sleep_timer(Some(minutes.get())).await?;
            }
            Action::CancelSleepTimer => group.set_sleep_timer(None).await?,
            Action::PlayFromQueue { position, version } => {
                let group = self.ready_group(room, true).await?;
                let (leader, position) = (&group.leader, position.get());
                let speaker = &group.speaker;
                speaker.play_from_queue(leader, position, *version).await?;
            }
            Action::RemoveFromQueue { position, version } => {
                group.remove_from_queue(position.get(), *version).await?;
            }
            Action::ClearQueue => group.clear_queue().await?,
        }
        Ok(())
    }

    async fn play_on_sonos(
        &self,
        room: &DeviceId,
        media: &MediaList,
        profile: Option<&ProfileId>,
        mode: PlayMode,
    ) -> Result<(), EngineError> {
        let leader = self.group_of(room).await?.leader;
        let person = self.sonos_person(profile, [room, &leader])?;
        let account = person
            .sonos
            .clone()
            .ok_or_else(|| EngineError::NotInSonos(person.name.clone()))?;
        let whole = |kind| kind != MediaKind::Artist;
        let media = self.expand(media, &person.id, whole).await?;
        for media in media.as_slice() {
            Enqueue::new(media, &account).map_err(SpeakerError::from)?;
        }
        let replaces = mode == PlayMode::Now;
        let (group, _adding) = self.ready_group_for(room, account.serial, replaces).await?;
        let speaker = &group.speaker;
        speaker.play(&group.leader, &media, &account, mode).await?;
        Ok(())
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
        } = action
        {
            let wanted = profile.clone();
            let profile = self.connect_profile(output, device, wanted)?;
            return self
                .play_on_connect(output, device, media, &profile, *mode)
                .await;
        }
        let profile = self.connect_user(output, device)?;
        let spotify = self.spotify(&profile)?;
        let failed = |error| self.failed(&profile, &spotify, error);
        let sound = match action {
            Action::Resume => Some(Sound::Resume),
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
            Action::Pause => spotify.pause(device).await.map_err(failed),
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
                self.start_sleep_timer(&output.id, device.clone(), profile.clone(), *minutes);
                Ok(())
            }
            Action::CancelSleepTimer => {
                self.cancel_sleep_timer(&output.id);
                Ok(())
            }
            Action::SetMuted { .. } => Err(EngineError::Unsupported("this device cannot be muted")),
            Action::Join { .. } | Action::Leave => {
                Err(EngineError::Unsupported("only Sonos rooms can be grouped"))
            }
            Action::PlayFromQueue { .. } | Action::RemoveFromQueue { .. } | Action::ClearQueue => {
                Err(EngineError::Unsupported(NO_QUEUE))
            }
            Action::Play { .. } | Action::Resume | Action::Next | Action::Previous => Ok(()),
        }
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
    fn connect_profile(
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
        mode: PlayMode,
    ) -> Result<(), EngineError> {
        let playable = |kind| matches!(kind, MediaKind::Track | MediaKind::Episode);
        let whole = match media.as_slice() {
            [one] if mode == PlayMode::Now && !playable(one.kind()) => Some(one),
            _ => None,
        };
        let tracks = match whole {
            Some(_) => None,
            None => Some(self.expand(media, profile, playable).await?),
        };
        let tracks = tracks.as_ref().map_or(&[][..], MediaList::as_slice);
        if mode != PlayMode::Now && tracks.len() > MAX_CONNECT_QUEUE {
            return Err(EngineError::Unsupported(
                "this device takes at most 20 tracks for its queue",
            ));
        }
        let spotify = self.spotify(profile)?;
        let _gate = self.enter_device(device).await;
        let (limit, sound) = if mode == PlayMode::Now {
            // What played before is replaced, so its limit does not count.
            let limit = self.device_limit_for(device, [profile]);
            let start = whole.map_or(Start::Tracks(tracks), Start::Collection);
            (limit, Sound::Start(start))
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
        let starts = matches!(sound, Sound::Start(_));
        let done = sound.make(spotify, device).await;
        if starts && done.is_ok() {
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
    async fn expand(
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
