//! One speaker: commands to it, and questions about it.

use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use otonari_core::{DeviceId, MediaList, MediaUri, PlayMode, Volume};
use reqwest::Method;
use tokio::sync::Mutex;
use tokio::time::sleep;

use crate::enqueue::EnqueueError;
use crate::favorites::{self, LinkedAccount};
use crate::monitor::Update;
use crate::network::read;
use crate::rendering::RenderingChange;
use crate::soap::{Request, Service, SoapError, parse_response};
use crate::topology::{Room, parse_groups};
use crate::transport::{
    Mode, TransportChange, account_serial, parse_duration, parse_item, parse_items, parse_serials,
    parse_status,
};
use crate::xml::{ParseError, parse};
use crate::{Account, Enqueue, Network, Token};

pub const PORT: u16 = 1400;
const TIMEOUT: Duration = Duration::from_secs(5);
/// An older speaker answers only once it has found the music.
const START_TIMEOUT: Duration = Duration::from_secs(20);
/// A speaker looks every track up before it answers, about 80 ms each. Giving up early would leave
/// tracks nobody checked.
const QUEUE_TIMEOUT: Duration = Duration::from_secs(30);
/// A speaker accepts 16 at once and refuses 50. With more, an older one answers nobody for
/// seconds, not even a pause.
const BATCH: usize = 6;
/// How long a speaker gets to start the music before the rest of a list keeps it busy.
const SETTLES: Duration = Duration::from_secs(1);
/// How much of a queue to read at once.
const PAGE: u32 = 200;
/// Where a room plays its queue from, followed by its ID.
const QUEUE: &str = "x-rincon-queue:";
/// How often to start over when the queue changes at the same moment.
const ATTEMPTS: usize = 5;
/// A minute less than a day, in minutes.
const LONGEST_SLEEP: u16 = 24 * 60 - 1;
/// How far to look for a track that somebody moved.
const NEARBY: u32 = 50;
/// The speaker's answer to a change based on an old look at the queue.
const OUTDATED: u16 = 1028;
/// The answer to a pause when nothing plays.
const NOT_PLAYING: u16 = 701;

#[derive(Debug, thiserror::Error)]
pub enum SpeakerError {
    #[error("{}", if .0.is_timeout() { "the speaker takes too long to answer" } else { "the speaker does not answer" })]
    Unreachable(#[from] reqwest::Error),
    #[error(transparent)]
    Soap(#[from] SoapError),
    #[error(transparent)]
    Enqueue(#[from] EnqueueError),
    #[error("Sonos chose another Spotify account (sn={actual:?} instead of {expected})")]
    WrongAccount { expected: u32, actual: Option<u32> },
    #[error("the speaker's answer is too long")]
    TooLong,
    #[error("the queue was changed by someone else at the same time")]
    QueueChanged,
}

impl From<ParseError> for SpeakerError {
    fn from(error: ParseError) -> Self {
        Self::Soap(error.into())
    }
}

type Answer = BTreeMap<String, String>;

/// Tracks in the queue, counted from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Range {
    first: u32,
    count: u32,
}

/// Every change raises `version` by one. A speaker refuses a change that names another version, so
/// nothing is ever removed based on an old look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Queue {
    length: u32,
    version: u32,
}

struct Found {
    tracks: Range,
    queue: Queue,
    serial: Option<u32>,
}

/// Whoever has music start, and may change their mind while it is being prepared.
pub trait Cue {
    fn is_wanted(&self) -> bool;
    /// The music plays, or would if it was still wanted.
    fn started(self);
}

/// Always wanted.
impl Cue for () {
    fn is_wanted(&self) -> bool {
        true
    }

    fn started(self) {}
}

/// Clones share a lock, so that two lists queued at once do not get mixed.
#[derive(Debug, Clone)]
pub struct Speaker {
    network: Network,
    address: SocketAddr,
    queueing: Arc<Mutex<()>>,
}

impl Speaker {
    pub fn new(network: Network, address: SocketAddr) -> Self {
        Self {
            network,
            address,
            queueing: Arc::default(),
        }
    }

    pub const fn address(&self) -> SocketAddr {
        self.address
    }

    pub async fn rooms(&self) -> Result<Vec<Room>, SpeakerError> {
        let body = self
            .send(
                Service::ZoneGroupTopology,
                "GetZoneGroupState",
                &[],
                TIMEOUT,
            )
            .await?;
        Ok(parse_groups(&body)?)
    }

    /// The Spotify accounts the household has saved favorites from.
    pub async fn linked_accounts(&self) -> Result<Vec<LinkedAccount>, SpeakerError> {
        let answer = self.browse("FV:2", 0, 200).await?;
        Ok(favorites::linked_accounts(text(&answer, "Result")?)?)
    }

    pub async fn resume(&self) -> Result<(), SpeakerError> {
        self.transport("Play", &[("Speed", "1")]).await.map(drop)
    }

    pub async fn pause(&self) -> Result<(), SpeakerError> {
        self.transport("Pause", &[]).await.map(drop)
    }

    pub async fn next(&self) -> Result<(), SpeakerError> {
        self.transport("Next", &[]).await.map(drop)
    }

    pub async fn previous(&self) -> Result<(), SpeakerError> {
        self.transport("Previous", &[]).await.map(drop)
    }

    pub async fn seek(&self, position_ms: u64) -> Result<(), SpeakerError> {
        let seconds = position_ms / 1000;
        let target = format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        );
        self.transport("Seek", &[("Unit", "REL_TIME"), ("Target", &target)])
            .await
            .map(drop)
    }

    pub async fn set_mode(&self, mode: Mode) -> Result<(), SpeakerError> {
        self.transport("SetPlayMode", &[("NewPlayMode", mode.as_str())])
            .await
            .map(drop)
    }

    pub async fn set_volume(&self, volume: Volume) -> Result<(), SpeakerError> {
        let volume = volume.percent().to_string();
        self.rendering("SetVolume", &[("DesiredVolume", &volume)])
            .await
            .map(drop)
    }

    pub async fn set_muted(&self, muted: bool) -> Result<(), SpeakerError> {
        let muted = if muted { "1" } else { "0" };
        self.rendering("SetMute", &[("DesiredMute", muted)])
            .await
            .map(drop)
    }

    /// Stops the music after `minutes`, or never. The speaker keeps the time, so it works even when
    /// Otonari is closed.
    pub async fn set_sleep_timer(&self, minutes: Option<u16>) -> Result<(), SpeakerError> {
        let time = minutes.map_or_else(String::new, |minutes| {
            let minutes = minutes.min(LONGEST_SLEEP);
            format!("{:02}:{:02}:00", minutes / 60, minutes % 60)
        });
        self.transport("ConfigureSleepTimer", &[("NewSleepTimerDuration", &time)])
            .await
            .map(drop)
    }

    /// Makes this room follow `leader`.
    pub async fn join(&self, leader: &DeviceId) -> Result<(), SpeakerError> {
        self.set_source(&format!("x-rincon:{}", leader.as_str()))
            .await
    }

    pub async fn leave(&self) -> Result<(), SpeakerError> {
        self.transport("BecomeCoordinatorOfStandaloneGroup", &[])
            .await
            .map(drop)
    }

    /// Everything in the queue, up to 1000 tracks.
    pub async fn list_queue(&self) -> Result<otonari_core::Queue, SpeakerError> {
        let (pages, version) = self.read_queue(1000).await?;
        let pages = pages.iter().map(|page| parse_items(page));
        let items = pages.collect::<Result<Vec<_>, _>>()?.concat();
        let current = self.current_track().await?;
        let exists = (1..=items.len()).contains(&(current as usize));
        Ok(otonari_core::Queue {
            current: exists.then_some(current),
            items,
            version,
            read_only: false,
        })
    }

    /// The `sn` of every account this group can be heard from: that of the current track, and of all
    /// others in the queue if that is what plays, or with `queued` in any case.
    pub async fn accounts(&self, queued: bool) -> Result<BTreeSet<u32>, SpeakerError> {
        let position = self.transport("GetPositionInfo", &[]).await?;
        let playing = position.get("TrackURI").and_then(|uri| account_serial(uri));
        let mut accounts: BTreeSet<_> = playing.into_iter().collect();
        let source = self.transport("GetMediaInfo", &[]).await?;
        let source = source.get("CurrentURI").map_or("", String::as_str);
        if queued || source.starts_with(QUEUE) {
            for page in self.read_queue(u32::MAX).await?.0 {
                accounts.extend(parse_serials(&page)?);
            }
        }
        Ok(accounts)
    }

    /// The queue's DIDL-Lite in pages, all from the same version.
    async fn read_queue(&self, most: u32) -> Result<(Vec<String>, u32), SpeakerError> {
        'attempt: for _ in 0..ATTEMPTS {
            let (mut pages, mut start, mut version) = (Vec::new(), 0, None);
            loop {
                let answer = self.browse("Q:0", start, PAGE).await?;
                let seen = number(&answer, "UpdateID")?;
                if *version.get_or_insert(seen) != seen {
                    continue 'attempt;
                }
                pages.push(text(&answer, "Result")?.to_owned());
                start += PAGE;
                if start >= number(&answer, "TotalMatches")?.min(most) {
                    return Ok((pages, seen));
                }
            }
        }
        Err(SpeakerError::QueueChanged)
    }

    /// Plays the track at `position`, counted from 1, unless the queue is not the one with
    /// `version` any more. `id` is this speaker's own ID.
    pub async fn play_from_queue(
        &self,
        id: &DeviceId,
        position: u32,
        version: u32,
    ) -> Result<(), SpeakerError> {
        if self.queue().await?.version != version {
            return Err(SpeakerError::QueueChanged);
        }
        self.set_source(&format!("{QUEUE}{}#0", id.as_str()))
            .await?;
        let position = position.to_string();
        self.transport("Seek", &[("Unit", "TRACK_NR"), ("Target", &position)])
            .await?;
        self.resume().await
    }

    /// Removes the track at `position`, unless the queue is not the one with `version` any more.
    pub async fn remove_from_queue(&self, position: u32, version: u32) -> Result<(), SpeakerError> {
        let track = Range {
            first: position,
            count: 1,
        };
        // The length is only used for what is added next.
        let queue = Queue { length: 0, version };
        self.remove(track, queue).await.map(drop)
    }

    pub async fn clear_queue(&self) -> Result<(), SpeakerError> {
        self.transport("RemoveAllTracksFromQueue", &[])
            .await
            .map(drop)
    }

    /// Plays or queues `media` from `account`. `id` is this speaker's own ID.
    ///
    /// The first item is queued and its account checked before anything else changes, so a wrong
    /// account leaves the queue as it was. It then plays while the others are still being added,
    /// unless `cue` says otherwise.
    pub async fn play(
        &self,
        id: &DeviceId,
        media: &MediaList,
        account: &Account,
        mode: PlayMode,
        cue: impl Cue,
    ) -> Result<(), SpeakerError> {
        // Refuses what Sonos cannot queue before the queue is touched.
        let items = media
            .as_slice()
            .iter()
            .map(|media| Enqueue::new(media, account))
            .collect::<Result<Vec<_>, _>>()?;
        let (first, rest) = items.split_at(1);
        let _queueing = self.queueing.lock().await;
        let (added, queue) = self.add_checked(first, account.serial, mode).await?;
        if mode == PlayMode::Now {
            let start = self.replace(first, account.serial, added, queue).await?;
            self.set_source(&format!("{QUEUE}{}#0", id.as_str()))
                .await?;
            let start = start.to_string();
            self.transport("Seek", &[("Unit", "TRACK_NR"), ("Target", &start)])
                .await?;
            self.start(&cue).await?;
            cue.started();
            if rest.is_empty() {
                return Ok(());
            }
            sleep(SETTLES).await;
            let queue = self.queue().await?;
            return self
                .add_rest(rest, queue.length + 1, queue)
                .await
                .map_err(|(error, _)| error);
        }
        let start = added.first + added.count;
        let Err((error, reached)) = self.add_rest(rest, start, queue).await else {
            return Ok(());
        };
        let undone = match reached {
            Some((end, queue)) => {
                let count = end - added.first;
                self.remove(Range { count, ..added }, queue).await.map(drop)
            }
            None => Err(SpeakerError::QueueChanged),
        };
        self.report_leftovers(undone);
        Err(error)
    }

    async fn start(&self, cue: &impl Cue) -> Result<(), SpeakerError> {
        if !cue.is_wanted() {
            return Ok(());
        }
        self.resume().await?;
        if cue.is_wanted() {
            return Ok(());
        }
        self.stay_paused().await
    }

    /// Pauses what plays, if anything does.
    pub async fn stay_paused(&self) -> Result<(), SpeakerError> {
        match self.pause().await {
            Err(SpeakerError::Soap(SoapError::Refused(NOT_PLAYING))) => Ok(()),
            paused => paused,
        }
    }

    /// Learns the `sn` behind `token` without a sound: queues `track`, looks, and removes it.
    pub async fn serial_of(
        &self,
        token: &Token,
        track: &MediaUri,
    ) -> Result<Option<u32>, SpeakerError> {
        let account = Account {
            token: token.clone(),
            serial: 0,
        };
        let item = Enqueue::new(track, &account)?;
        let _queueing = self.queueing.lock().await;
        let (added, queue) = self
            .add_somewhere(std::slice::from_ref(&item), PlayMode::Last)
            .await?;
        let found = self.find_added(&item, added, queue).await;
        self.take_back(&item, added, queue).await?;
        found.map(|found| found.serial)
    }

    /// How far the current track is. `None` when nothing is loaded.
    pub async fn position(&self) -> Result<Option<u64>, SpeakerError> {
        let answer = self.transport("GetPositionInfo", &[]).await?;
        Ok(answer.get("RelTime").and_then(|time| parse_duration(time)))
    }

    pub async fn volume(&self) -> Result<Volume, SpeakerError> {
        let answer = self.rendering("GetVolume", &[]).await?;
        let volume = number(&answer, "CurrentVolume")?;
        Ok(Volume::new(u8::try_from(volume).unwrap_or(u8::MAX)))
    }

    /// Asks for everything events would tell.
    pub async fn look(&self, room: DeviceId) -> Result<[Update; 2], SpeakerError> {
        // A busy speaker makes each of them wait, so they wait together.
        let (state, settings, position, volume, muted) = tokio::try_join!(
            self.transport("GetTransportInfo", &[]),
            self.transport("GetTransportSettings", &[]),
            self.transport("GetPositionInfo", &[]),
            self.rendering("GetVolume", &[]),
            self.rendering("GetMute", &[]),
        )?;
        let get =
            |answer: &Answer, name| answer.get(name).filter(|value| !value.is_empty()).cloned();
        let track_uri = get(&position, "TrackURI");
        let item = get(&position, "TrackMetaData")
            .filter(|didl| didl != "NOT_IMPLEMENTED")
            .map(|didl| parse_item(&didl, track_uri.as_deref()))
            .transpose()?;
        let change = TransportChange {
            status: get(&state, "CurrentTransportState").and_then(|state| parse_status(&state)),
            mode: get(&settings, "PlayMode").and_then(|mode| Mode::parse(&mode)),
            item: Some(item),
            account_serial: track_uri.as_deref().and_then(account_serial),
        };
        let volume = get(&volume, "CurrentVolume").and_then(|value| value.parse().ok());
        Ok([
            Update::Transport {
                room: room.clone(),
                change,
                position_ms: get(&position, "RelTime").and_then(|time| parse_duration(&time)),
            },
            Update::Rendering {
                room,
                change: RenderingChange {
                    volume: volume.map(Volume::new),
                    muted: get(&muted, "CurrentMute").map(|value| value == "1"),
                },
            },
        ])
    }

    /// Adds `item` and makes sure that it belongs to the right account. Takes it back if not.
    async fn add_checked(
        &self,
        item: &[Enqueue],
        expected: u32,
        mode: PlayMode,
    ) -> Result<(Range, Queue), SpeakerError> {
        let (added, queue) = self.add_somewhere(item, mode).await?;
        let error = match self.find_added(&item[0], added, queue).await {
            Ok(found) if found.serial == Some(expected) => return Ok((found.tracks, found.queue)),
            Ok(Found { serial, .. }) => SpeakerError::WrongAccount {
                expected,
                actual: serial,
            },
            Err(error) => error,
        };
        let undone = self.take_back(&item[0], added, queue).await;
        self.report_leftovers(undone);
        Err(error)
    }

    /// Adds `item` where `mode` wants it. Nothing has changed yet when the speaker calls our look at
    /// the queue outdated, so it is safe to look again.
    async fn add_somewhere(
        &self,
        item: &[Enqueue],
        mode: PlayMode,
    ) -> Result<(Range, Queue), SpeakerError> {
        for _ in 0..ATTEMPTS {
            let queue = self.queue().await?;
            let position = match mode {
                PlayMode::Now | PlayMode::Last => queue.length + 1,
                PlayMode::Next => self.current_track().await?.min(queue.length) + 1,
            };
            match self.add(item, position, queue).await {
                Err(SpeakerError::QueueChanged) => {}
                result => return result,
            }
        }
        Err(SpeakerError::QueueChanged)
    }

    /// Removes everything but `added`, which holds `item` and is at the end of the queue. Returns
    /// where `item` is afterwards.
    async fn replace(
        &self,
        item: &[Enqueue],
        serial: u32,
        added: Range,
        queue: Queue,
    ) -> Result<u32, SpeakerError> {
        let old = Range {
            first: 1,
            count: added.first - 1,
        };
        if old.count == 0 {
            return Ok(1);
        }
        match self.remove(old, queue).await {
            Err(SpeakerError::QueueChanged) => {}
            result => return result.map(|_| 1),
        }
        // Nobody knows any more which tracks are the old ones. All of them were to go.
        self.transport("RemoveAllTracksFromQueue", &[]).await?;
        let (added, _) = self.add_checked(item, serial, PlayMode::Last).await?;
        Ok(added.first)
    }

    /// Adds `items` from `position` on. When that fails, also tells how far it got, unless somebody
    /// else changed the queue meanwhile: then nobody knows which tracks are ours.
    async fn add_rest(
        &self,
        items: &[Enqueue],
        mut position: u32,
        mut queue: Queue,
    ) -> Result<(), (SpeakerError, Option<(u32, Queue)>)> {
        let mut alone = true;
        for batch in items.chunks(BATCH) {
            let mut attempt = 1;
            (position, queue) = loop {
                let at_the_end = position > queue.length;
                match self.add(batch, position, queue).await {
                    Ok((added, now)) => break (added.first + added.count, now),
                    Err(SpeakerError::QueueChanged) if attempt < ATTEMPTS => {
                        attempt += 1;
                        alone = false;
                        queue = self.queue().await.map_err(|error| (error, None))?;
                        let end = queue.length + 1;
                        position = if at_the_end { end } else { position.min(end) };
                    }
                    Err(error) => return Err((error, alone.then_some((position, queue)))),
                }
            };
        }
        Ok(())
    }

    async fn add(
        &self,
        items: &[Enqueue],
        position: u32,
        queue: Queue,
    ) -> Result<(Range, Queue), SpeakerError> {
        let join =
            |part: fn(&Enqueue) -> &str| items.iter().map(part).collect::<Vec<_>>().join(" ");
        let (uris, metadata) = (join(|item| &item.uri), join(|item| &item.metadata));
        let answer = self
            .change_queue(
                "AddMultipleURIsToQueue",
                &[
                    ("UpdateID", &queue.version.to_string()),
                    ("NumberOfURIs", &items.len().to_string()),
                    ("EnqueuedURIs", &uris),
                    ("EnqueuedURIsMetaData", &metadata),
                    ("ContainerURI", ""),
                    ("ContainerMetaData", ""),
                    ("DesiredFirstTrackNumberEnqueued", &position.to_string()),
                    ("EnqueueAsNext", "0"),
                ],
            )
            .await?;
        let added = Range {
            first: number(&answer, "FirstTrackNumberEnqueued")?,
            count: number(&answer, "NumTracksAdded")?,
        };
        let queue = Queue {
            length: number(&answer, "NewQueueLength")?,
            version: number(&answer, "NewUpdateID")?,
        };
        Ok((added, queue))
    }

    async fn remove(&self, tracks: Range, queue: Queue) -> Result<Queue, SpeakerError> {
        let answer = self
            .change_queue(
                "RemoveTrackRangeFromQueue",
                &[
                    ("UpdateID", &queue.version.to_string()),
                    ("StartingIndex", &tracks.first.to_string()),
                    ("NumberOfTracks", &tracks.count.to_string()),
                ],
            )
            .await?;
        Ok(Queue {
            length: queue.length.saturating_sub(tracks.count),
            version: number(&answer, "NewUpdateID")?,
        })
    }

    /// Removes `item` again, which was added at `added`.
    async fn take_back(
        &self,
        item: &Enqueue,
        mut added: Range,
        mut queue: Queue,
    ) -> Result<(), SpeakerError> {
        for _ in 0..ATTEMPTS {
            match self.remove(added, queue).await {
                Err(SpeakerError::QueueChanged) => {}
                result => return result.map(drop),
            }
            let found = self.find_added(item, added, queue).await?;
            (added, queue) = (found.tracks, found.queue);
        }
        Err(SpeakerError::QueueChanged)
    }

    /// Cleaning up failed after something else did, which matters more to the caller.
    fn report_leftovers(&self, undone: Result<(), SpeakerError>) {
        if let Err(error) = undone {
            tracing::warn!(error = &error as &dyn std::error::Error, address = %self.address, "tracks stay in the queue");
        }
    }

    async fn change_queue(
        &self,
        action: &str,
        arguments: &[(&str, &str)],
    ) -> Result<Answer, SpeakerError> {
        let arguments = [&[("InstanceID", "0")], arguments].concat();
        let body = self
            .send(Service::AvTransport, action, &arguments, QUEUE_TIMEOUT)
            .await?;
        match parse_response(&body) {
            Err(SoapError::Refused(OUTDATED)) => Err(SpeakerError::QueueChanged),
            answer => Ok(answer?),
        }
    }

    /// Where `item` is now and whose account it plays from. It is at `added` unless somebody changed
    /// the queue since. A single track is then found by its ID, but what came out of an album or a
    /// playlist cannot be told from other tracks.
    async fn find_added(
        &self,
        item: &Enqueue,
        added: Range,
        queue: Queue,
    ) -> Result<Found, SpeakerError> {
        let start = added.first.saturating_sub(1 + NEARBY);
        let answer = self.browse("Q:0", start, 2 * NEARBY + 1).await?;
        let now = Queue {
            length: number(&answer, "TotalMatches")?,
            version: number(&answer, "UpdateID")?,
        };
        let document = parse(text(&answer, "Result")?)?;
        let uris = document
            .descendants()
            .filter(|node| node.tag_name().name() == "res")
            .filter_map(|node| node.text());
        let rows = (start + 1..).zip(uris);
        if now.version == queue.version {
            let serial = rows
                .filter(|(position, _)| *position == added.first)
                .find_map(|(_, uri)| account_serial(uri));
            return Ok(Found {
                tracks: added,
                queue,
                serial,
            });
        }
        let id = |uri: &str| uri.split('?').next().map(str::to_owned);
        rows.filter(|(_, uri)| id(uri) == id(&item.uri))
            .min_by_key(|(position, _)| position.abs_diff(added.first))
            .map(|(first, uri)| Found {
                tracks: Range { first, count: 1 },
                queue: now,
                serial: account_serial(uri),
            })
            .ok_or(SpeakerError::QueueChanged)
    }

    async fn queue(&self) -> Result<Queue, SpeakerError> {
        let answer = self.browse("Q:0", 0, 1).await?;
        Ok(Queue {
            length: number(&answer, "TotalMatches")?,
            version: number(&answer, "UpdateID")?,
        })
    }

    async fn current_track(&self) -> Result<u32, SpeakerError> {
        let answer = self.transport("GetPositionInfo", &[]).await?;
        number(&answer, "Track")
    }

    async fn set_source(&self, uri: &str) -> Result<(), SpeakerError> {
        self.transport(
            "SetAVTransportURI",
            &[("CurrentURI", uri), ("CurrentURIMetaData", "")],
        )
        .await
        .map(drop)
    }

    async fn browse(&self, id: &str, start: u32, count: u32) -> Result<Answer, SpeakerError> {
        let arguments = [
            ("ObjectID", id),
            ("BrowseFlag", "BrowseDirectChildren"),
            ("Filter", "*"),
            ("StartingIndex", &start.to_string()),
            ("RequestedCount", &count.to_string()),
            ("SortCriteria", ""),
        ];
        self.call(Service::ContentDirectory, "Browse", &arguments)
            .await
    }

    async fn transport(
        &self,
        action: &str,
        arguments: &[(&str, &str)],
    ) -> Result<Answer, SpeakerError> {
        let arguments = [&[("InstanceID", "0")], arguments].concat();
        self.call(Service::AvTransport, action, &arguments).await
    }

    async fn rendering(
        &self,
        action: &str,
        arguments: &[(&str, &str)],
    ) -> Result<Answer, SpeakerError> {
        let arguments = [&[("InstanceID", "0"), ("Channel", "Master")], arguments].concat();
        self.call(Service::RenderingControl, action, &arguments)
            .await
    }

    async fn call(
        &self,
        service: Service,
        action: &str,
        arguments: &[(&str, &str)],
    ) -> Result<Answer, SpeakerError> {
        let timeout = if action == "Play" {
            START_TIMEOUT
        } else {
            TIMEOUT
        };
        Ok(parse_response(
            &self.send(service, action, arguments, timeout).await?,
        )?)
    }

    /// The raw answer. A refusal is an HTTP error with the reason in its body, so the status alone
    /// is not one.
    async fn send(
        &self,
        service: Service,
        action: &str,
        arguments: &[(&str, &str)],
        timeout: Duration,
    ) -> Result<String, SpeakerError> {
        let request = Request::new(service, action, arguments);
        let answer = self
            .network
            .request(
                Method::POST,
                &format!("http://{}{}", self.address, request.path),
            )
            .timeout(timeout)
            .header("Content-Type", "text/xml; charset=\"utf-8\"")
            .header("SOAPACTION", request.action)
            .body(request.body)
            .send()
            .await?;
        read(answer).await?.ok_or(SpeakerError::TooLong)
    }
}

fn text<'a>(answer: &'a Answer, name: &'static str) -> Result<&'a str, SpeakerError> {
    Ok(answer.get(name).ok_or(ParseError::Missing(name))?)
}

fn number(answer: &Answer, name: &'static str) -> Result<u32, SpeakerError> {
    Ok(answer
        .get(name)
        .and_then(|value| value.parse().ok())
        .ok_or(ParseError::Missing(name))?)
}
