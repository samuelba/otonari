//! Watches one speaker, either as a room or for how the rooms are grouped. Each watcher does one thing
//! after the other, so its news is in order, and a slow speaker holds up nobody else.
//!
//! Some speakers send their events many seconds late. So an event only says that it is time to ask,
//! and a speaker is also asked after commands, and now and then without any reason.

use std::collections::VecDeque;
use std::convert::Infallible;
use std::time::Duration;

use futures::future::join_all;
use otonari_core::DeviceId;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, Interval, MissedTickBehavior, interval, sleep_until, timeout};

use crate::events::{Notification, Subscriber, Subscription};
use crate::monitor::{Report, Timing, Update};
use crate::soap::Service;
use crate::topology::Room;
use crate::transport::TransportChange;
use crate::{ParseError, Speaker, SpeakerError, rendering, topology, transport};

const INBOX: usize = 16;
/// When to ask after a command. Music needs a moment to start.
const AFTER_COMMAND: [Duration; 6] = [
    Duration::ZERO,
    Duration::from_millis(400),
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(7),
];
const AFTER_VOLUME: [Duration; 1] = [Duration::from_millis(400)];
/// A speaker that takes longer to answer is told about by its events.
const PATIENCE: Duration = Duration::from_secs(2);

#[derive(Debug)]
pub enum Subject {
    Groups,
    Room(DeviceId),
}

/// Why to ask soon.
#[derive(Debug, Clone, Copy)]
pub enum Nudge {
    Command,
    Volume,
}

#[derive(Debug)]
pub enum News {
    Groups(Vec<Room>),
    Room(Update),
    /// The groups can neither be heard nor asked for.
    Lost(SpeakerError),
}

/// One kind of event. Until the first one arrives, the speaker is asked instead.
#[derive(Debug)]
struct Source {
    service: Service,
    subscription: Option<Subscription>,
    heard: bool,
}

impl Source {
    /// Renews the subscription. Subscribes if there is none, for example because the speaker refused
    /// before or has restarted, and then tells `false`.
    async fn renew(
        &mut self,
        subscriber: &Subscriber,
        speaker: &Speaker,
        inbox: &mpsc::Sender<Notification>,
    ) -> bool {
        if let Some(subscription) = self.subscription.take() {
            match subscriber.renew(speaker, &subscription).await {
                Ok(()) => {
                    self.subscription = Some(subscription);
                    return true;
                }
                Err(error) => {
                    tracing::debug!(error = &error as &dyn std::error::Error, address = %speaker.address(), "subscribing again");
                    subscriber.cancel(subscription).await;
                }
            }
        }
        self.heard = false;
        match subscriber
            .subscribe(speaker, self.service, inbox.clone())
            .await
        {
            Ok(subscription) => self.subscription = Some(subscription),
            Err(error) => {
                tracing::debug!(error = &error as &dyn std::error::Error, address = %speaker.address(), "no events");
            }
        }
        false
    }
}

#[derive(Debug)]
pub struct Watcher {
    speaker: Speaker,
    subject: Subject,
    subscriber: Subscriber,
    timing: Timing,
    sources: Vec<Source>,
    subscribed_at: Instant,
    asked_at: Instant,
    nudges: mpsc::UnboundedReceiver<Nudge>,
    /// When to ask next because of a command.
    planned: VecDeque<Instant>,
}

/// Nobody wants the news any more.
struct Unwanted;

struct Reports {
    from: u64,
    sender: mpsc::Sender<Report>,
}

impl Reports {
    async fn send(&self, news: News) -> Result<(), Unwanted> {
        let from = self.from;
        let report = Report { from, news };
        self.sender.send(report).await.map_err(|_| Unwanted)
    }
}

impl Watcher {
    pub fn new(
        speaker: Speaker,
        subject: Subject,
        subscriber: Subscriber,
        timing: Timing,
        nudges: mpsc::UnboundedReceiver<Nudge>,
    ) -> Self {
        let services = match subject {
            Subject::Groups => &[Service::ZoneGroupTopology][..],
            Subject::Room(_) => &[Service::AvTransport, Service::RenderingControl],
        };
        let source = |service: &Service| Source {
            service: *service,
            subscription: None,
            heard: false,
        };
        Self {
            speaker,
            subject,
            subscriber,
            timing,
            sources: services.iter().map(source).collect(),
            subscribed_at: Instant::now(),
            asked_at: Instant::now(),
            nudges,
            planned: VecDeque::new(),
        }
    }

    /// Runs until `stop` is dropped, then ends the subscriptions.
    pub async fn run(
        mut self,
        id: u64,
        sender: mpsc::Sender<Report>,
        mut stop: oneshot::Receiver<Infallible>,
    ) {
        let reports = Reports { from: id, sender };
        let (sender, mut inbox) = mpsc::channel(INBOX);
        loop {
            // Never interrupted: the speaker would keep a subscription that nobody can end.
            self.renew(&sender).await;
            tokio::select! {
                _ = &mut stop => break,
                due = self.listen(&reports, &mut inbox) => if due.is_err() { break },
            }
        }
        drop(inbox);
        let subscriptions = self.sources.into_iter().filter_map(|one| one.subscription);
        join_all(subscriptions.map(|one| self.subscriber.cancel(one))).await;
    }

    /// Until the subscriptions have to be renewed.
    async fn listen(
        &mut self,
        reports: &Reports,
        inbox: &mut mpsc::Receiver<Notification>,
    ) -> Result<(), Unwanted> {
        let mut poll = ticker(self.timing.poll);
        let due = Instant::now() + self.timing.renew;
        loop {
            let planned = self.planned.front().copied();
            tokio::select! {
                Some(first) = inbox.recv() => {
                    let mut events = vec![first];
                    while let Ok(event) = inbox.try_recv() {
                        events.push(event);
                    }
                    self.hear(&events, reports).await?;
                }
                Some(nudge) = self.nudges.recv() => self.plan(nudge),
                () = sleep_until(planned.unwrap_or(due)), if planned.is_some() => {
                    let _ = self.look(reports).await?;
                }
                _ = poll.tick() => {
                    if self.is_silent() {
                        if let Err(error) = self.look(reports).await? {
                            self.miss(error, reports).await?;
                        }
                    } else if self.asked_at.elapsed() >= self.timing.check {
                        let _ = self.look(reports).await?;
                    }
                }
                () = sleep_until(due) => return Ok(()),
            }
        }
    }

    fn plan(&mut self, nudge: Nudge) {
        let later = match nudge {
            Nudge::Command => &AFTER_COMMAND[..],
            // One question is enough for a volume that is still being turned.
            Nudge::Volume if self.planned.is_empty() => &AFTER_VOLUME,
            Nudge::Volume => return,
        };
        let now = Instant::now();
        self.planned = later.iter().map(|later| now + *later).collect();
    }

    async fn renew(&mut self, inbox: &mpsc::Sender<Notification>) {
        let (subscriber, speaker) = (&self.subscriber, &self.speaker);
        let sources = self.sources.iter_mut();
        let renewed = join_all(sources.map(|one| one.renew(subscriber, speaker, inbox))).await;
        if renewed.contains(&false) {
            self.subscribed_at = Instant::now();
        }
    }

    fn is_silent(&self) -> bool {
        let waiting = |source: &Source| {
            source.subscription.is_none() || self.subscribed_at.elapsed() >= self.timing.silence
        };
        self.sources
            .iter()
            .any(|source| !source.heard && waiting(source))
    }

    /// Asks the speaker and tells what it says. The inner error is its own.
    async fn look(&mut self, reports: &Reports) -> Result<Result<(), SpeakerError>, Unwanted> {
        sleep_until(self.asked_at + self.timing.gap).await;
        self.asked_at = Instant::now();
        self.planned.retain(|planned| *planned > self.asked_at);
        let news = match &self.subject {
            Subject::Groups => {
                let rooms = self.speaker.rooms().await;
                rooms.map(|rooms| vec![News::Groups(rooms)])
            }
            Subject::Room(room) => {
                let updates = self.speaker.look(room.clone()).await;
                updates.map(|updates| updates.map(News::Room).into())
            }
        };
        self.asked_at = Instant::now();
        match news {
            Ok(news) => {
                for news in news {
                    reports.send(news).await?;
                }
                Ok(Ok(()))
            }
            Err(error) => Ok(Err(error)),
        }
    }

    /// After a speaker that sends no events did not answer either.
    async fn miss(&self, error: SpeakerError, reports: &Reports) -> Result<(), Unwanted> {
        match &self.subject {
            Subject::Groups => reports.send(News::Lost(error)).await,
            Subject::Room(room) => {
                let error = &error as &dyn std::error::Error;
                tracing::debug!(error, room = room.as_str(), "a room does not answer");
                Ok(())
            }
        }
    }

    /// Asks, because `events` may be old. What they say counts only if there is no answer.
    async fn hear(&mut self, events: &[Notification], reports: &Reports) -> Result<(), Unwanted> {
        let mut told = Vec::new();
        for event in events {
            match self.read(event) {
                Ok(news) => {
                    for source in &mut self.sources {
                        source.heard |= source.service == event.service;
                    }
                    told.push(news);
                }
                // Some events are about other things, like alarms and updates.
                Err(ParseError::Missing(part)) => {
                    tracing::debug!(part, address = %self.speaker.address(), "nothing new in an event");
                }
                Err(error) => {
                    let error = &error as &dyn std::error::Error;
                    tracing::warn!(error, address = %self.speaker.address(), "ignored an event");
                }
            }
        }
        if told.is_empty() {
            return Ok(());
        }
        for failure in told.iter().filter_map(only_failure) {
            reports.send(failure).await?;
        }
        if let Ok(answer) = timeout(PATIENCE, self.look(reports)).await
            && answer?.is_ok()
        {
            return Ok(());
        }
        for news in told {
            reports.send(news).await?;
        }
        Ok(())
    }

    fn read(&self, event: &Notification) -> Result<News, ParseError> {
        let Subject::Room(room) = &self.subject else {
            return topology::parse_groups(&event.body).map(News::Groups);
        };
        let room = room.clone();
        Ok(News::Room(match event.service {
            Service::RenderingControl => Update::Rendering {
                room,
                change: rendering::parse_event(&event.body)?,
            },
            _ => Update::Transport {
                room,
                change: transport::parse_event(&event.body)?,
                // Events leave it out.
                position_ms: None,
            },
        }))
    }
}

/// What `news` says about a song that did not play. The speaker does not tell when it is asked.
fn only_failure(news: &News) -> Option<News> {
    let News::Room(Update::Transport { room, change, .. }) = news else {
        return None;
    };
    let failure = Some(change.failure.clone()?);
    Some(News::Room(Update::Transport {
        room: room.clone(),
        change: TransportChange {
            failure,
            ..TransportChange::default()
        },
        position_ms: None,
    }))
}

fn ticker(period: Duration) -> Interval {
    let mut ticker = interval(period);
    ticker.reset();
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
    ticker
}
