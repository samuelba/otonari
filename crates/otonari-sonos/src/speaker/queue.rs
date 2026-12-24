//! Puts music into a speaker's queue.
//!
//! While an older speaker plays, it needs about a second for every track that is added, and answers
//! nothing else meanwhile, not even a pause. While it is paused, it is ten times as fast.

use std::collections::VecDeque;
use std::time::Duration;

use otonari_core::{DeviceId, MediaList, MediaUri, PlayMode};
use roxmltree::Document;

use super::{Answer, QUEUE, Speaker, number, text};
use crate::cue::Cue;
use crate::error::SpeakerError;
use crate::soap::{Service, SoapError, parse_response};
use crate::transport::account_serial;
use crate::xml::parse;
use crate::{Account, Enqueue, Token};

/// A speaker looks every track up before it answers, about 80 ms each. Giving up early would leave
/// tracks nobody checked.
const QUEUE_TIMEOUT: Duration = Duration::from_secs(30);
/// How many tracks of a list are added before it plays. The others follow with [`Speaker::extend`].
const FIRST: u32 = 5;
/// A speaker accepts 16 at once and refuses 50. With more, an older one answers nobody for seconds.
const BATCH: usize = 2;
/// How often to start over when the queue changes at the same moment.
pub(super) const ATTEMPTS: usize = 5;
/// How far to look for a track that somebody moved.
const NEARBY: u32 = 50;
/// How far to look before the rest of a list is given up.
const LONGEST: u32 = 1000;
/// The speaker's answer to a change based on an old look at the queue.
const OUTDATED: u16 = 1028;
/// The speaker's answer to music that does not exist, or that is private to somebody else.
const NOT_FOUND: u16 = 800;

/// Tracks in the queue, counted from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Range {
    pub first: u32,
    pub count: u32,
}

/// Every change raises `version` by one. A speaker refuses a change that names another version, so
/// nothing is ever removed based on an old look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Queue {
    pub length: u32,
    pub version: u32,
}

struct Found {
    tracks: Range,
    queue: Queue,
    serial: Option<u32>,
}

/// What to play.
#[derive(Debug, Clone, Copy)]
pub enum Music<'a> {
    List(&'a MediaList),
    /// An album or a playlist, starting with `track`, which should be at `position`, counted from 0.
    Within {
        whole: &'a MediaUri,
        position: u32,
        track: &'a MediaUri,
    },
}

/// The tracks of a list that are not in the queue yet.
#[derive(Debug)]
pub struct Rest {
    items: VecDeque<Enqueue>,
    /// The address of the last one that is in the queue, and where.
    last: String,
    at: Range,
    queue: Queue,
}

impl Rest {
    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

impl Speaker {
    /// Replaces the queue with `music` from `account` and plays it. `id` is this speaker's own ID.
    /// Returns what is left to add with [`extend`](Self::extend).
    ///
    /// The first item is queued and its account checked before anything else changes, so a wrong
    /// account leaves the queue as it was. The speaker should be paused before, which makes this
    /// much faster.
    pub async fn play(
        &self,
        id: &DeviceId,
        music: Music<'_>,
        account: &Account,
        cue: &mut impl Cue,
    ) -> Result<Option<Rest>, SpeakerError> {
        // Refuses what Sonos cannot queue before the queue is touched.
        let items = match music {
            Music::List(media) => enqueue_all(media, account)?,
            Music::Within { whole, .. } => vec![Enqueue::new(whole, account)?],
        };
        let (first, others) = items.split_at(1);
        let _queueing = self.queueing.lock().await;
        if cue.is_replaced() {
            return Ok(None);
        }
        let (added, queue) = self
            .add_checked(first, account.serial, PlayMode::Last)
            .await?;
        let before = match music {
            Music::List(_) => Ok(0),
            Music::Within {
                position, track, ..
            } => self.find_within(added, position, track).await,
        };
        if before.is_err() || cue.is_replaced() {
            let undone = self.take_back(&first[0], added, queue).await;
            self.report_leftovers(undone);
            return before.map(|_| None);
        }
        let (start, queue) = self.replace(first, account.serial, added, queue).await?;
        let mut rest = Rest {
            items: others.iter().cloned().collect(),
            last: String::new(),
            at: Range {
                first: start + added.count - 1,
                count: 1,
            },
            queue,
        };
        if !rest.is_empty() {
            rest.last = self.uri_at(rest.at.first).await?;
            self.add_first(&mut rest, cue).await;
        }
        self.set_source(&format!("{QUEUE}{}#0", id.as_str()))
            .await?;
        let start = (start + before?).to_string();
        self.transport("Seek", &[("Unit", "TRACK_NR"), ("Target", &start)])
            .await?;
        self.start(cue).await?;
        cue.started();
        Ok((!rest.is_empty()).then_some(rest))
    }

    /// Adds so many tracks that nobody notices the others are missing.
    async fn add_first(&self, rest: &mut Rest, cue: &impl Cue) {
        // An album may be enough.
        while rest.at.first < FIRST && !rest.is_empty() && !cue.is_replaced() {
            if let Err(error) = self.add_next(rest, BATCH).await {
                let error = &error as &dyn std::error::Error;
                tracing::warn!(error, address = %self.address, "the list has to wait");
                return;
            }
        }
    }

    /// Adds one more item of `rest` behind the last one, or leaves it out if Sonos refuses it. Fails
    /// with [`QueueChanged`](SpeakerError::QueueChanged) when the last one is not in the queue any
    /// more, because somebody chose other music.
    pub async fn extend(&self, rest: &mut Rest, cue: &impl Cue) -> Result<(), SpeakerError> {
        let _queueing = self.queueing.lock().await;
        if cue.is_replaced() {
            return Ok(());
        }
        match self.add_next(rest, 1).await {
            Err(
                error @ (SpeakerError::Soap(SoapError::Refused(_)) | SpeakerError::NotOnSpotify(_)),
            ) => {
                let error = &error as &dyn std::error::Error;
                tracing::warn!(error, address = %self.address, "the speaker refused one of a list");
                rest.items.pop_front();
                Ok(())
            }
            result => result,
        }
    }

    async fn add_next(&self, rest: &mut Rest, count: usize) -> Result<(), SpeakerError> {
        let items: Vec<_> = rest.items.iter().take(count).cloned().collect();
        if items.is_empty() {
            return Ok(());
        }
        for _ in 0..ATTEMPTS {
            let position = rest.at.first + rest.at.count;
            match self.add(&items, position, rest.queue).await {
                Err(SpeakerError::QueueChanged) => {
                    let found = self.find_last(rest).await?;
                    (rest.at, rest.queue) = (found.tracks, found.queue);
                }
                Err(error) => return Err(error),
                Ok((added, queue)) => {
                    let first = (added.first + added.count).saturating_sub(1);
                    rest.at = Range { first, count: 1 };
                    rest.queue = queue;
                    rest.items.drain(..items.len());
                    rest.last = self.uri_at(first).await?;
                    return Ok(());
                }
            }
        }
        Err(SpeakerError::QueueChanged)
    }

    async fn find_last(&self, rest: &Rest) -> Result<Found, SpeakerError> {
        let found = self.find_added(&rest.last, rest.at, rest.queue).await;
        if matches!(found, Err(SpeakerError::QueueChanged)) {
            // Somebody may have put a long list before it.
            return self
                .find_among(2 * LONGEST, &rest.last, rest.at, rest.queue)
                .await;
        }
        found
    }

    /// What an album or a playlist has turned into cannot be known before.
    async fn uri_at(&self, position: u32) -> Result<String, SpeakerError> {
        let answer = self.browse("Q:0", position.saturating_sub(1), 1).await?;
        let document = parse(text(&answer, "Result")?)?;
        let uri = uris(&document).next().map(str::to_owned);
        uri.ok_or(SpeakerError::QueueChanged)
    }

    /// Adds `media` from `account` to the queue: all of it, or nothing.
    pub async fn enqueue(
        &self,
        media: &MediaList,
        account: &Account,
        place: PlayMode,
    ) -> Result<(), SpeakerError> {
        let items = enqueue_all(media, account)?;
        let (first, others) = items.split_at(1);
        let _queueing = self.queueing.lock().await;
        let (added, queue) = self.add_checked(first, account.serial, place).await?;
        let end = added.first + added.count;
        let Err((error, reached)) = self.add_rest(others, end, queue).await else {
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

    /// How many tracks of the list at `added` come before `track`, which should be `position`. Some
    /// lists have tracks that Sonos leaves out.
    async fn find_within(
        &self,
        added: Range,
        position: u32,
        track: &MediaUri,
    ) -> Result<u32, SpeakerError> {
        let start = position.saturating_sub(NEARBY);
        let first = added.first - 1 + start;
        let answer = self.browse("Q:0", first, 2 * NEARBY + 1).await?;
        let document = parse(text(&answer, "Result")?)?;
        let wanted = track.to_string().replace(':', "%3a");
        (start..added.count)
            .zip(uris(&document))
            .filter(|(_, uri)| uri.contains(&wanted))
            .map(|(place, _)| place)
            .min_by_key(|place| place.abs_diff(position))
            .ok_or(SpeakerError::NotInList)
    }

    async fn start(&self, cue: &impl Cue) -> Result<(), SpeakerError> {
        if cue.is_wanted() {
            self.resume().await?;
        }
        if cue.is_wanted() {
            return Ok(());
        }
        self.stay_paused().await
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
        let found = self.find_added(&item.uri, added, queue).await;
        self.take_back(&item, added, queue).await?;
        found.map(|found| found.serial)
    }

    /// Adds `item` and makes sure that it belongs to the right account. Takes it back if not.
    async fn add_checked(
        &self,
        item: &[Enqueue],
        expected: u32,
        mode: PlayMode,
    ) -> Result<(Range, Queue), SpeakerError> {
        let (added, queue) = self.add_somewhere(item, mode).await?;
        let error = match self.find_added(&item[0].uri, added, queue).await {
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
    ) -> Result<(u32, Queue), SpeakerError> {
        let old = Range {
            first: 1,
            count: added.first - 1,
        };
        if old.count == 0 {
            return Ok((1, queue));
        }
        match self.remove(old, queue).await {
            Err(SpeakerError::QueueChanged) => {}
            result => return result.map(|queue| (1, queue)),
        }
        // Nobody knows any more which tracks are the old ones. All of them were to go.
        self.transport("RemoveAllTracksFromQueue", &[]).await?;
        let (added, queue) = self.add_checked(item, serial, PlayMode::Last).await?;
        Ok((added.first, queue))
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
            .await;
        let answer = match answer {
            Err(SpeakerError::Soap(SoapError::Refused(NOT_FOUND))) => {
                let media: Vec<_> = items.iter().map(|item| item.media.to_string()).collect();
                return Err(SpeakerError::NotOnSpotify(media.join(" or ")));
            }
            answer => answer?,
        };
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

    pub(super) async fn remove(&self, tracks: Range, queue: Queue) -> Result<Queue, SpeakerError> {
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
            let found = self.find_added(&item.uri, added, queue).await?;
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

    pub(super) async fn change_queue(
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

    /// Where the item with `uri` is now and whose account it plays from. It is at `added` unless somebody changed
    /// the queue since. A single track is then found by its ID, but what came out of an album or a
    /// playlist cannot be told from other tracks.
    async fn find_added(
        &self,
        uri: &str,
        added: Range,
        queue: Queue,
    ) -> Result<Found, SpeakerError> {
        // A speaker that plays takes long to list many.
        let found = self.find_among(1, uri, added, queue).await;
        if matches!(found, Err(SpeakerError::QueueChanged)) {
            return self.find_among(2 * NEARBY + 1, uri, added, queue).await;
        }
        found
    }

    /// Looks at `count` tracks around `added`.
    async fn find_among(
        &self,
        count: u32,
        uri: &str,
        added: Range,
        queue: Queue,
    ) -> Result<Found, SpeakerError> {
        let start = added.first.saturating_sub(1 + count / 2);
        let answer = self.browse("Q:0", start, count).await?;
        let now = Queue {
            length: number(&answer, "TotalMatches")?,
            version: number(&answer, "UpdateID")?,
        };
        let document = parse(text(&answer, "Result")?)?;
        let rows = (start + 1..).zip(uris(&document));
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
        rows.filter(|(_, row)| id(row) == id(uri))
            .min_by_key(|(position, _)| position.abs_diff(added.first))
            .map(|(first, uri)| Found {
                tracks: Range { first, count: 1 },
                queue: now,
                serial: account_serial(uri),
            })
            .ok_or(SpeakerError::QueueChanged)
    }
}

fn enqueue_all(media: &MediaList, account: &Account) -> Result<Vec<Enqueue>, SpeakerError> {
    let media = media.as_slice().iter();
    let items = media.map(|media| Enqueue::new(media, account));
    Ok(items.collect::<Result<_, _>>()?)
}

fn uris<'a>(document: &'a Document<'_>) -> impl Iterator<Item = &'a str> {
    let rows = document.descendants();
    rows.filter(|node| node.tag_name().name() == "res")
        .filter_map(|node| node.text())
}
