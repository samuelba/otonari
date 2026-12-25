//! One speaker: commands to it, and questions about it.

use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use otonari_core::{DeviceId, Status, Volume};
use reqwest::Method;
use tokio::sync::Mutex;
use tokio::time::{Instant, sleep};

use crate::Network;
use crate::error::SpeakerError;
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
use crate::xml::ParseError;

mod queue;

use queue::{ATTEMPTS, Queue, Range};
pub use queue::{Music, Rest};

pub const PORT: u16 = 1400;
const TIMEOUT: Duration = Duration::from_secs(5);
/// An older speaker answers only once it has found the music, or handed it over to another room.
const START_TIMEOUT: Duration = Duration::from_secs(20);
/// How long a room that leaves its group waits for a song that is still loading.
const LONGEST_LOADING: Duration = Duration::from_secs(5);
const LOOK_AGAIN: Duration = Duration::from_millis(300);
/// How much of a queue to read at once.
const PAGE: u32 = 200;
/// Where a room plays its queue from, followed by its ID.
const QUEUE: &str = "x-rincon-queue:";
const LEAVE: &str = "BecomeCoordinatorOfStandaloneGroup";
/// The answer to a pause when nothing plays.
const NOT_PLAYING: u16 = 701;
/// The answer to a skip past either end of the queue.
const NO_SUCH_TRACK: u16 = 711;

type Answer = BTreeMap<String, String>;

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
        self.skip("Next").await
    }

    pub async fn previous(&self) -> Result<(), SpeakerError> {
        self.skip("Previous").await
    }

    async fn skip(&self, action: &str) -> Result<(), SpeakerError> {
        match self.transport(action, &[]).await {
            Err(SpeakerError::Soap(SoapError::Refused(NO_SUCH_TRACK))) => {
                Err(SpeakerError::EndOfQueue)
            }
            done => done.map(drop),
        }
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

    pub async fn set_crossfade(&self, crossfade: bool) -> Result<(), SpeakerError> {
        let mode = if crossfade { "1" } else { "0" };
        self.transport("SetCrossfadeMode", &[("CrossfadeMode", mode)])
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

    /// Leaves the group. When this room led it, another one goes on with the music and a copy of the
    /// queue. `left` hears which one, before anything else is added to the queue of this room.
    pub async fn leave(&self, left: impl FnOnce(Option<&DeviceId>)) -> Result<(), SpeakerError> {
        // What is being added right now would be missing in the copy.
        let _queueing = self.queueing.lock().await;
        self.finish_loading().await;
        let answer = self.transport(LEAVE, &[]).await?;
        let heir = answer.get("DelegatedGroupCoordinatorID");
        left(heir.and_then(|id| id.parse().ok()).as_ref());
        Ok(())
    }

    /// Music that is still loading would stop in the other rooms.
    async fn finish_loading(&self) {
        let start = Instant::now();
        while matches!(self.status().await, Ok(Some(Status::Loading)))
            && start.elapsed() < LONGEST_LOADING
        {
            sleep(LOOK_AGAIN).await;
        }
    }

    async fn status(&self) -> Result<Option<Status>, SpeakerError> {
        let answer = self.transport("GetTransportInfo", &[]).await?;
        let state = answer.get("CurrentTransportState");
        Ok(state.and_then(|state| parse_status(state)))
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
            coming: 0,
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

    /// Puts the track at `position` in front of the one at `before`, unless the queue is not the one
    /// with `version` any more.
    pub async fn move_in_queue(
        &self,
        position: u32,
        before: u32,
        version: u32,
    ) -> Result<(), SpeakerError> {
        let [position, before, version] = [position, before, version].map(|n| n.to_string());
        let arguments = [
            ("StartingIndex", position.as_str()),
            ("NumberOfTracks", "1"),
            ("InsertBefore", &before),
            ("UpdateID", &version),
        ];
        self.change_queue("ReorderTracksInQueue", &arguments)
            .await
            .map(drop)
    }

    pub async fn clear_queue(&self) -> Result<(), SpeakerError> {
        self.transport("RemoveAllTracksFromQueue", &[])
            .await
            .map(drop)
    }

    /// Pauses what plays, if anything does.
    pub async fn stay_paused(&self) -> Result<(), SpeakerError> {
        match self.pause().await {
            Err(SpeakerError::Soap(SoapError::Refused(NOT_PLAYING))) => Ok(()),
            paused => paused,
        }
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
        let (state, settings, crossfade, position, volume, muted) = tokio::try_join!(
            self.transport("GetTransportInfo", &[]),
            self.transport("GetTransportSettings", &[]),
            self.transport("GetCrossfadeMode", &[]),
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
            crossfade: get(&crossfade, "CrossfadeMode").map(|value| value == "1"),
            item: Some(item),
            account_serial: track_uri.as_deref().and_then(account_serial),
            failure: None,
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
        let timeout = match action {
            "Play" | LEAVE => START_TIMEOUT,
            _ => TIMEOUT,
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
