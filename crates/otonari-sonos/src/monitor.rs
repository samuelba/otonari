//! Follows the whole household: finds the rooms, listens to them, and starts over when they vanish.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::time::Duration;

use otonari_core::DeviceId;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{sleep, timeout};

use crate::events::{Listener, Subscriber};
use crate::rendering::RenderingChange;
use crate::speaker::PORT;
use crate::topology::Room;
use crate::transport::TransportChange;
use crate::watcher::{News, Nudge, Subject, Watcher};
use crate::{Network, Speaker, SpeakerError, discovery};

const DISCOVERY: Duration = Duration::from_millis(1500);
const BACKLOG: usize = 64;
/// How long speakers get to end the subscriptions.
const GOODBYE: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Update {
    /// Every room there is now. Empty when the household cannot be reached.
    Rooms(Vec<Room>),
    Transport {
        room: DeviceId,
        change: TransportChange,
        position_ms: Option<u64>,
    },
    Rendering {
        room: DeviceId,
        change: RenderingChange,
    },
}

#[derive(Debug, Clone)]
pub struct Config {
    /// Speakers to ask instead of searching, for networks that block multicast. One is enough.
    pub seeds: Vec<SocketAddr>,
    pub event_port: u16,
    pub event_address: Option<SocketAddr>,
    pub timing: Timing,
}

#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// Speakers send the current state right after subscribing. One that stays silent this long
    /// cannot reach us and is polled.
    pub silence: Duration,
    pub poll: Duration,
    /// How often a speaker is asked although it sends events, because they can be late.
    pub check: Duration,
    /// A speaker is left alone for this long after each answer.
    pub gap: Duration,
    pub renew: Duration,
    pub retry: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            silence: Duration::from_secs(5),
            poll: Duration::from_secs(2),
            check: Duration::from_secs(10),
            gap: Duration::from_millis(400),
            renew: Duration::from_secs(120),
            retry: Duration::from_secs(10),
        }
    }
}

#[derive(Debug, thiserror::Error)]
enum Interrupted {
    #[error("no speaker answers")]
    NobodyHome,
    #[error("the speaker that knows the groups is gone: {0}")]
    Lost(SpeakerError),
    #[error("cannot listen for events: {0}")]
    Network(#[from] std::io::Error),
    #[error("nobody is interested any more")]
    Closed,
}

/// What a command may have changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Changed {
    Room(DeviceId),
    /// Only how loud the room is.
    Volume(DeviceId),
    Groups,
}

/// Runs until `updates` is closed, and then tells the speakers to send no more events. Asks at once
/// about what comes from `changes`.
pub async fn run(
    network: Network,
    config: Config,
    updates: mpsc::Sender<Update>,
    changes: mpsc::UnboundedReceiver<Changed>,
) {
    let (running, mut ended) = mpsc::channel(1);
    let mut household = Household {
        network,
        config,
        updates: updates.clone(),
        changes,
        running,
        rooms: Vec::new(),
        watched: BTreeMap::new(),
        started: 0,
    };
    tokio::select! {
        () = updates.closed() => {}
        () = household.keep_following() => {}
    }
    drop(household);
    // Until the last watcher has said goodbye.
    let _ = timeout(GOODBYE, ended.recv()).await;
}

/// What a watcher found out, and which one.
#[derive(Debug)]
pub struct Report {
    pub from: u64,
    pub news: News,
}

/// Stops the watcher when dropped.
#[derive(Debug)]
struct Watched {
    address: SocketAddr,
    watcher: u64,
    nudge: mpsc::UnboundedSender<Nudge>,
    _stop: oneshot::Sender<Infallible>,
}

/// Where new watchers report to, and what they listen with.
struct Links {
    subscriber: Subscriber,
    reports: mpsc::Sender<Report>,
}

struct Household {
    network: Network,
    config: Config,
    updates: mpsc::Sender<Update>,
    changes: mpsc::UnboundedReceiver<Changed>,
    /// Every watcher has a copy while it runs.
    running: mpsc::Sender<Infallible>,
    rooms: Vec<Room>,
    watched: BTreeMap<DeviceId, Watched>,
    started: u64,
}

impl Household {
    /// Returns when nobody wants the updates any more.
    async fn keep_following(&mut self) {
        loop {
            let Err(error) = self.follow().await;
            self.watched.clear();
            match error {
                Interrupted::Closed => return,
                // Another room may still answer, so the rooms stay until none does.
                Interrupted::Lost(_) => tracing::info!(
                    error = &error as &dyn std::error::Error,
                    "asking another Sonos speaker"
                ),
                _ => {
                    tracing::warn!(
                        error = &error as &dyn std::error::Error,
                        "lost the Sonos household, trying again"
                    );
                    if self.set_rooms(Vec::new(), None).await.is_err() {
                        return;
                    }
                    sleep(self.config.timing.retry).await;
                }
            }
        }
    }

    async fn follow(&mut self) -> Result<Infallible, Interrupted> {
        let (first, rooms) = self.find().await?;
        let listener = Listener::start(
            self.network.clone(),
            self.config.event_port,
            self.config.event_address,
        )
        .await?;
        let (sender, mut reports) = mpsc::channel(BACKLOG);
        let links = Links {
            subscriber: listener.subscriber().clone(),
            reports: sender,
        };
        self.set_rooms(rooms, Some(&links)).await?;
        let groups = self.watch(first, Subject::Groups, &links);
        loop {
            let report = tokio::select! {
                report = reports.recv() => report.ok_or(Interrupted::Closed)?,
                Some(changed) = self.changes.recv() => {
                    let (watched, nudge) = match &changed {
                        Changed::Room(room) => (self.watched.get(room), Nudge::Command),
                        Changed::Volume(room) => (self.watched.get(room), Nudge::Volume),
                        Changed::Groups => (Some(&groups), Nudge::Command),
                    };
                    if let Some(watched) = watched {
                        // Fails only when the watcher has just ended.
                        let _ = watched.nudge.send(nudge);
                    }
                    continue;
                }
            };
            match report.news {
                News::Groups(rooms) if report.from == groups.watcher => {
                    self.set_rooms(rooms, Some(&links)).await?;
                }
                News::Lost(error) if report.from == groups.watcher => {
                    return Err(Interrupted::Lost(error));
                }
                News::Room(update) if self.is_current(report.from) => self.send(update).await?,
                _ => {}
            }
        }
    }

    /// The first speaker that answers, and the rooms it knows.
    async fn find(&self) -> Result<(Speaker, Vec<Room>), Interrupted> {
        let known = self.rooms.iter().map(|room| room.address).collect();
        if let Some(found) = self.ask(known).await {
            return Ok(found);
        }
        let addresses = if self.config.seeds.is_empty() {
            let found = discovery::discover(DISCOVERY).await?;
            found
                .into_iter()
                .map(|address| SocketAddr::new(address, PORT))
                .collect()
        } else {
            self.config.seeds.clone()
        };
        self.ask(addresses).await.ok_or(Interrupted::NobodyHome)
    }

    async fn ask(&self, addresses: Vec<SocketAddr>) -> Option<(Speaker, Vec<Room>)> {
        for address in addresses {
            let speaker = Speaker::new(self.network.clone(), address);
            match speaker.rooms().await {
                Ok(rooms) if !rooms.is_empty() => return Some((speaker, rooms)),
                Ok(_) => {}
                Err(error) => {
                    tracing::debug!(error = &error as &dyn std::error::Error, %address, "not a usable speaker");
                }
            }
        }
        None
    }

    /// Tells about `rooms` if they changed, and watches exactly those. Without `links`, none.
    async fn set_rooms(
        &mut self,
        rooms: Vec<Room>,
        links: Option<&Links>,
    ) -> Result<(), Interrupted> {
        self.watched.retain(|id, watched| {
            rooms
                .iter()
                .any(|room| room.uuid == *id && room.address == watched.address)
        });
        if rooms != self.rooms || rooms.is_empty() {
            self.send(Update::Rooms(rooms.clone())).await?;
        }
        for room in &rooms {
            let Some(links) = links.filter(|_| !self.watched.contains_key(&room.uuid)) else {
                continue;
            };
            let speaker = Speaker::new(self.network.clone(), room.address);
            let watched = self.watch(speaker, Subject::Room(room.uuid.clone()), links);
            self.watched.insert(room.uuid.clone(), watched);
        }
        self.rooms = rooms;
        Ok(())
    }

    fn watch(&mut self, speaker: Speaker, subject: Subject, links: &Links) -> Watched {
        self.started += 1;
        let (stop, stopped) = oneshot::channel();
        let address = speaker.address();
        let (nudge, nudges) = mpsc::unbounded_channel();
        let watcher = Watcher::new(
            speaker,
            subject,
            links.subscriber.clone(),
            self.config.timing,
            nudges,
        );
        let running = self.running.clone();
        let watching = watcher.run(self.started, links.reports.clone(), stopped);
        tokio::spawn(async move {
            watching.await;
            drop(running);
        });
        Watched {
            address,
            watcher: self.started,
            nudge,
            _stop: stop,
        }
    }

    /// Whether `watcher` still watches a room. A stopped one may have had something under way.
    fn is_current(&self, watcher: u64) -> bool {
        self.watched
            .values()
            .any(|watched| watched.watcher == watcher)
    }

    async fn send(&self, update: Update) -> Result<(), Interrupted> {
        self.updates
            .send(update)
            .await
            .map_err(|_| Interrupted::Closed)
    }
}
