//! Watches one speaker, either as a room or for how the rooms are grouped. Each watcher does one thing
//! after the other, so its news is in order, and a slow speaker holds up nobody else.

use std::convert::Infallible;
use std::time::Duration;

use otonari_core::DeviceId;
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, Interval, MissedTickBehavior, interval};

use crate::events::{Notification, Subscriber, Subscription};
use crate::monitor::{Report, Timing, Update};
use crate::soap::Service;
use crate::topology::Room;
use crate::{ParseError, Speaker, SpeakerError, rendering, topology, transport};

const INBOX: usize = 16;

#[derive(Debug)]
pub enum Subject {
    Groups,
    Room(DeviceId),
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

#[derive(Debug)]
pub struct Watcher {
    speaker: Speaker,
    subject: Subject,
    subscriber: Subscriber,
    timing: Timing,
    sources: Vec<Source>,
    subscribed_at: Instant,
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
    pub fn new(speaker: Speaker, subject: Subject, subscriber: Subscriber, timing: Timing) -> Self {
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
        }
    }

    /// Runs until `stop` is dropped, then ends the subscriptions.
    pub async fn run(
        mut self,
        id: u64,
        sender: mpsc::Sender<Report>,
        stop: oneshot::Receiver<Infallible>,
    ) {
        let reports = Reports { from: id, sender };
        tokio::select! {
            _ = stop => {}
            _ = self.watch(&reports) => {}
        }
        for source in self.sources {
            if let Some(subscription) = source.subscription {
                self.subscriber.cancel(subscription).await;
            }
        }
    }

    async fn watch(&mut self, reports: &Reports) -> Result<Infallible, Unwanted> {
        let (sender, mut inbox) = mpsc::channel(INBOX);
        let mut poll = ticker(self.timing.poll);
        let mut renew = ticker(self.timing.renew);
        self.renew(&sender).await;
        loop {
            tokio::select! {
                notification = inbox.recv() => {
                    if let Some(notification) = notification {
                        self.hear(notification, reports).await?;
                    }
                }
                _ = poll.tick() => {
                    if self.is_silent() {
                        self.ask(reports).await?;
                    }
                }
                _ = renew.tick() => self.renew(&sender).await,
            }
        }
    }

    /// Renews what there is and subscribes to what is missing, for example because the speaker
    /// refused before or has restarted.
    async fn renew(&mut self, inbox: &mpsc::Sender<Notification>) {
        for source in &mut self.sources {
            if let Some(subscription) = source.subscription.take() {
                match self.subscriber.renew(&self.speaker, &subscription).await {
                    Ok(()) => {
                        source.subscription = Some(subscription);
                        continue;
                    }
                    Err(error) => {
                        tracing::debug!(error = &error as &dyn std::error::Error, address = %self.speaker.address(), "subscribing again");
                        self.subscriber.cancel(subscription).await;
                    }
                }
            }
            source.heard = false;
            self.subscribed_at = Instant::now();
            match self
                .subscriber
                .subscribe(&self.speaker, source.service, inbox.clone())
                .await
            {
                Ok(subscription) => source.subscription = Some(subscription),
                Err(error) => {
                    tracing::debug!(error = &error as &dyn std::error::Error, address = %self.speaker.address(), "no events");
                }
            }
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

    async fn ask(&self, reports: &Reports) -> Result<(), Unwanted> {
        match &self.subject {
            Subject::Groups => match self.speaker.rooms().await {
                Ok(rooms) => reports.send(News::Groups(rooms)).await,
                Err(error) => reports.send(News::Lost(error)).await,
            },
            Subject::Room(room) => {
                match self.speaker.look(room.clone()).await {
                    Ok(updates) => {
                        for update in updates {
                            reports.send(News::Room(update)).await?;
                        }
                    }
                    Err(error) => {
                        tracing::debug!(
                            error = &error as &dyn std::error::Error,
                            room = room.as_str(),
                            "a room does not answer"
                        );
                    }
                }
                Ok(())
            }
        }
    }

    async fn hear(&mut self, event: Notification, reports: &Reports) -> Result<(), Unwanted> {
        let news = match self.read(&event).await {
            Ok(news) => news,
            // Some events are about other things, like alarms and updates.
            Err(ParseError::Missing(part)) => {
                tracing::debug!(part, address = %self.speaker.address(), "nothing new in an event");
                return Ok(());
            }
            Err(error) => {
                tracing::warn!(error = &error as &dyn std::error::Error, address = %self.speaker.address(), "ignored an event");
                return Ok(());
            }
        };
        for source in &mut self.sources {
            source.heard |= source.service == event.service;
        }
        reports.send(news).await
    }

    async fn read(&self, event: &Notification) -> Result<News, ParseError> {
        let Subject::Room(room) = &self.subject else {
            return topology::parse_groups(&event.body).map(News::Groups);
        };
        let room = room.clone();
        if event.service == Service::RenderingControl {
            let change = rendering::parse_event(&event.body)?;
            return Ok(News::Room(Update::Rendering { room, change }));
        }
        let change = transport::parse_event(&event.body)?;
        // Events leave the position out.
        let position_ms = self.speaker.position().await.unwrap_or_else(|error| {
            tracing::debug!(
                error = &error as &dyn std::error::Error,
                room = room.as_str(),
                "no position"
            );
            None
        });
        Ok(News::Room(Update::Transport {
            room,
            change,
            position_ms,
        }))
    }
}

/// Ticks for the first time after `period`.
fn ticker(period: Duration) -> Interval {
    let mut ticker = interval(period);
    ticker.reset();
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
    ticker
}
