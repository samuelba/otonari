//! One speaker: commands to it, and questions about it.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use otonari_core::{DeviceId, MediaList, MediaUri, PlayMode, Volume};
use reqwest::Method;
use tokio::sync::Mutex;

use crate::enqueue::EnqueueError;
use crate::favorites::{self, LinkedAccount};
use crate::monitor::Update;
use crate::network::read;
use crate::rendering::RenderingChange;
use crate::soap::{Request, Service, SoapError, parse_response};
use crate::topology::{Room, parse_groups};
use crate::transport::{
    Mode, TransportChange, account_serial, parse_duration, parse_item, parse_status,
};
use crate::xml::{ParseError, find, parse};
use crate::{Account, Enqueue, Network, Token};

pub const PORT: u16 = 1400;
const TIMEOUT: Duration = Duration::from_secs(5);
/// A speaker looks every track up before it answers, about 80 ms each. Giving up early would leave
/// tracks nobody checked.
const QUEUE_TIMEOUT: Duration = Duration::from_secs(30);
/// The most a speaker is known to accept at once. It refuses 50.
const BATCH: usize = 16;
/// How often to start over when the queue changes at the same moment.
const ATTEMPTS: usize = 5;
/// The speaker's answer to a change based on an old look at the queue.
const OUTDATED: u16 = 1028;

#[derive(Debug, thiserror::Error)]
pub enum SpeakerError {
    #[error("the speaker does not answer: {0}")]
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

    /// Plays or queues `media` from `account`. `id` is this speaker's own ID.
    ///
    /// The first item is queued and its account checked before anything else changes, so a wrong
    /// account leaves the queue as it was. It then plays while the others are still being added.
    pub async fn play(
        &self,
        id: &DeviceId,
        media: &MediaList,
        account: &Account,
        mode: PlayMode,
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
            self.replace(first, account.serial, added, queue).await?;
            self.set_source(&format!("x-rincon-queue:{}#0", id.as_str()))
                .await?;
            self.transport("Seek", &[("Unit", "TRACK_NR"), ("Target", "1")])
                .await?;
            self.resume().await?;
            if rest.is_empty() {
                return Ok(());
            }
            let queue = self.queue().await?;
            return self
                .add_rest(rest, queue.length + 1, queue)
                .await
                .map_err(|(error, _)| error);
        }
        let start = added.first + added.count;
        let Err((error, (end, queue))) = self.add_rest(rest, start, queue).await else {
            return Ok(());
        };
        let ours = Range {
            first: added.first,
            count: end - added.first,
        };
        self.undo(ours, queue).await;
        Err(error)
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
        let item = [Enqueue::new(track, &account)?];
        let _queueing = self.queueing.lock().await;
        let (added, queue) = self.add_somewhere(&item, PlayMode::Last).await?;
        let serial = self.serial_at(added.first, queue).await;
        self.remove(added, queue).await?;
        serial
    }

    /// How far the current track is. `None` when nothing is loaded.
    pub async fn position(&self) -> Result<Option<u64>, SpeakerError> {
        let answer = self.transport("GetPositionInfo", &[]).await?;
        Ok(answer.get("RelTime").and_then(|time| parse_duration(time)))
    }

    /// Asks for everything events would tell.
    pub async fn look(&self, room: DeviceId) -> Result<[Update; 2], SpeakerError> {
        let state = self.transport("GetTransportInfo", &[]).await?;
        let settings = self.transport("GetTransportSettings", &[]).await?;
        let position = self.transport("GetPositionInfo", &[]).await?;
        let volume = self.rendering("GetVolume", &[]).await?;
        let muted = self.rendering("GetMute", &[]).await?;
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
        let error = match self.serial_at(added.first, queue).await {
            Ok(actual) if actual == Some(expected) => return Ok((added, queue)),
            Ok(actual) => SpeakerError::WrongAccount { expected, actual },
            Err(error) => error,
        };
        self.undo(added, queue).await;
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

    /// Removes everything but `added`, which holds `item` and is at the end of the queue.
    async fn replace(
        &self,
        item: &[Enqueue],
        serial: u32,
        added: Range,
        queue: Queue,
    ) -> Result<(), SpeakerError> {
        let old = Range {
            first: 1,
            count: added.first - 1,
        };
        if old.count == 0 {
            return Ok(());
        }
        match self.remove(old, queue).await {
            Err(SpeakerError::QueueChanged) => {}
            result => return result.map(drop),
        }
        // Nobody knows any more which tracks are the old ones. All of them were to go.
        self.transport("RemoveAllTracksFromQueue", &[]).await?;
        self.add_checked(item, serial, PlayMode::Last)
            .await
            .map(drop)
    }

    /// Adds `items` from `position` on. When that fails, also tells how far it got.
    async fn add_rest(
        &self,
        items: &[Enqueue],
        mut position: u32,
        mut queue: Queue,
    ) -> Result<(), (SpeakerError, (u32, Queue))> {
        for batch in items.chunks(BATCH) {
            let mut attempt = 1;
            loop {
                match self.add(batch, position, queue).await {
                    Ok((added, now)) => {
                        position = added.first + added.count;
                        queue = now;
                        break;
                    }
                    Err(SpeakerError::QueueChanged) if attempt < ATTEMPTS => {
                        attempt += 1;
                        let now = self
                            .queue()
                            .await
                            .map_err(|error| (error, (position, queue)))?;
                        position = position.min(now.length + 1);
                        queue = now;
                    }
                    Err(error) => return Err((error, (position, queue))),
                }
            }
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

    /// Takes `tracks` back after a failure, which matters more to the caller than this one.
    async fn undo(&self, tracks: Range, queue: Queue) {
        if let Err(error) = self.remove(tracks, queue).await {
            tracing::warn!(%error, address = %self.address, "tracks stay in the queue");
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

    /// The account of the track at `position`, if the queue is still the one we know.
    async fn serial_at(&self, position: u32, queue: Queue) -> Result<Option<u32>, SpeakerError> {
        let answer = self.browse("Q:0", position.saturating_sub(1), 1).await?;
        if number(&answer, "UpdateID")? != queue.version {
            return Err(SpeakerError::QueueChanged);
        }
        let document = parse(text(&answer, "Result")?)?;
        Ok(find(document.root(), "res")
            .and_then(|node| node.text())
            .and_then(account_serial))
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
        Ok(parse_response(
            &self.send(service, action, arguments, TIMEOUT).await?,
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
