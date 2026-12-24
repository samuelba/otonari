//! Follows a fake household of two rooms. Each has its own address, so it can fail on its own.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{Request, Response, StatusCode};
use otonari_core::{Cause, DeviceId, Status, Volume};
use otonari_sonos::Network;
use otonari_sonos::monitor::{Changed, Config, Timing, Update, run};
use otonari_sonos::topology::Room;
use tokio::sync::mpsc::{Receiver, UnboundedSender, channel, unbounded_channel};
use tokio::time::{sleep, timeout};

const SOON: Duration = Duration::from_secs(5);
const LONG: Duration = Duration::from_secs(60);
const SERVICES: [&str; 2] = ["AVTransport", "RenderingControl"];

#[derive(Debug)]
struct Behaviour {
    /// What the speaker says when it is asked.
    status: &'static str,
    volume: u8,
    groups: Vec<(&'static str, &'static str)>,
    /// The service whose subscriptions are refused, or `/` for all.
    refuses: Option<&'static str>,
    /// Waits this long before every answer.
    delay: Duration,
    /// Waits this long before each answer about the position, first to last.
    position_delays: Vec<Duration>,
    forgets: bool,
    looks: usize,
    looks_at_once: usize,
    most_looks_at_once: usize,
    /// Service path and callback of every subscription.
    callbacks: Vec<(String, String)>,
    renewals: BTreeMap<String, usize>,
    cancelled: usize,
}

impl Default for Behaviour {
    fn default() -> Self {
        Self {
            status: "PLAYING",
            volume: 17,
            groups: BOTH.to_vec(),
            refuses: None,
            delay: Duration::ZERO,
            position_delays: Vec::new(),
            forgets: false,
            looks: 0,
            looks_at_once: 0,
            most_looks_at_once: 0,
            callbacks: Vec::new(),
            renewals: BTreeMap::new(),
            cancelled: 0,
        }
    }
}

#[derive(Debug)]
struct Fake {
    id: &'static str,
    /// Both rooms, for what this one tells about groups.
    addresses: Arc<Mutex<Vec<SocketAddr>>>,
    behaviour: Mutex<Behaviour>,
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('"', "&quot;")
}

fn event(property: &str, inner: &str) -> String {
    format!("<e><p><{property}>{}</{property}></p></e>", escape(inner))
}

fn last_change(fields: &str) -> String {
    event("LastChange", &format!("<Event>{fields}</Event>"))
}

fn volume(percent: u8) -> String {
    last_change(&format!(r#"<Volume channel="Master" val="{percent}"/>"#))
}

fn transport(state: &str) -> String {
    last_change(&format!(r#"<TransportState val="{state}"/>"#))
}

impl Fake {
    fn set<T>(&self, change: impl FnOnce(&mut Behaviour) -> T) -> T {
        change(&mut self.behaviour.lock().unwrap())
    }

    /// Changes the volume, and says so.
    async fn turn(&self, percent: u8) {
        self.set(|behaviour| behaviour.volume = percent);
        self.notify("RenderingControl", volume(percent)).await;
    }

    async fn regroup(&self, groups: &[(&'static str, &'static str)]) {
        self.set(|behaviour| behaviour.groups = groups.to_vec());
        self.notify("ZoneGroupTopology", self.groups(groups)).await;
    }

    fn groups(&self, members: &[(&str, &str)]) -> String {
        let addresses = self.addresses.lock().unwrap().clone();
        let groups: String = members
            .iter()
            .map(|(id, coordinator)| {
                let address = addresses[usize::from(*id == "RINCON_B")];
                format!(
                    r#"<ZoneGroup Coordinator="{coordinator}"><ZoneGroupMember UUID="{id}"
                       ZoneName="{id}" Location="http://{address}/xml/device_description.xml"/>
                       </ZoneGroup>"#
                )
            })
            .collect::<Vec<_>>()
            .concat();
        event(
            "ZoneGroupState",
            &format!("<ZoneGroupState><ZoneGroups>{groups}</ZoneGroups></ZoneGroupState>"),
        )
    }

    /// Sends `body` to the newest subscription for `service`.
    async fn notify(&self, service: &str, body: String) {
        let callback = self.set(|behaviour| {
            let mut callbacks = behaviour.callbacks.iter().rev();
            callbacks
                .find(|(path, _)| path.contains(service))
                .expect("subscribed")
                .1
                .clone()
        });
        let answer = reqwest::Client::new()
            .request("NOTIFY".parse().unwrap(), callback)
            .body(body)
            .send()
            .await
            .unwrap();
        assert_eq!(answer.status(), StatusCode::OK);
    }

    fn subscribe(&self, path: &str, callback: Option<&str>) -> Response<Body> {
        self.set(|behaviour| {
            let refused = behaviour.refuses.is_some_and(|part| path.contains(part));
            if refused || (behaviour.forgets && callback.is_none()) {
                return Response::builder()
                    .status(StatusCode::PRECONDITION_FAILED)
                    .body(Body::empty())
                    .unwrap();
            }
            match callback {
                Some(callback) => behaviour.callbacks.push((
                    path.to_owned(),
                    callback.trim_matches(['<', '>']).to_owned(),
                )),
                None => *behaviour.renewals.entry(path.to_owned()).or_default() += 1,
            }
            Response::builder()
                .header("SID", "uuid:1")
                .body(Body::empty())
                .unwrap()
        })
    }
}

const BOTH: [(&str, &str); 2] = [("RINCON_A", "RINCON_A"), ("RINCON_B", "RINCON_B")];

async fn answer(State(fake): State<Arc<Fake>>, request: Request<Body>) -> Response<Body> {
    let (request, _) = request.into_parts();
    let header = |name: &str| {
        request
            .headers
            .get(name)
            .map(|value| value.to_str().unwrap().to_owned())
    };
    let delay = fake.set(|behaviour| behaviour.delay);
    match request.method.as_str() {
        "SUBSCRIBE" => {
            sleep(delay).await;
            fake.subscribe(request.uri.path(), header("CALLBACK").as_deref())
        }
        "UNSUBSCRIBE" => {
            fake.set(|behaviour| behaviour.cancelled += 1);
            Response::new(Body::empty())
        }
        _ => {
            let action = header("SOAPACTION").unwrap();
            let action = action.trim_matches('"').split_once('#').unwrap().1;
            let extra = fake.set(|behaviour| {
                if action == "GetTransportInfo" {
                    behaviour.looks += 1;
                    behaviour.looks_at_once += 1;
                    behaviour.most_looks_at_once =
                        behaviour.most_looks_at_once.max(behaviour.looks_at_once);
                }
                if action == "GetPositionInfo" && !behaviour.position_delays.is_empty() {
                    return behaviour.position_delays.remove(0);
                }
                Duration::ZERO
            });
            sleep(delay + extra).await;
            let (status, volume, groups) = fake.set(|behaviour| {
                let groups = behaviour.groups.clone();
                (behaviour.status, behaviour.volume, groups)
            });
            let status = format!("<CurrentTransportState>{status}</CurrentTransportState>");
            let volume = format!("<CurrentVolume>{volume}</CurrentVolume>");
            let values = match action {
                "GetZoneGroupState" => return Response::new(Body::from(fake.groups(&groups))),
                "GetTransportInfo" => &status,
                "GetTransportSettings" => "<PlayMode>NORMAL</PlayMode>",
                "GetPositionInfo" => "<TrackURI/><TrackMetaData/><RelTime>0:00:42</RelTime>",
                "GetVolume" => &volume,
                _ => {
                    fake.set(|behaviour| {
                        behaviour.looks_at_once = behaviour.looks_at_once.saturating_sub(1);
                    });
                    "<CurrentMute>0</CurrentMute>"
                }
            };
            Response::new(Body::from(format!(
                "<Envelope><Body><R>{values}</R></Body></Envelope>"
            )))
        }
    }
}

const TIMING: Timing = Timing {
    silence: Duration::from_millis(50),
    poll: Duration::from_millis(50),
    check: LONG,
    gap: Duration::ZERO,
    renew: Duration::from_millis(100),
    retry: Duration::from_millis(50),
};

fn config(seed: SocketAddr, timing: Timing) -> Config {
    Config {
        seeds: vec![seed],
        event_port: 0,
        event_address: None,
        timing,
    }
}

struct Home {
    a: Arc<Fake>,
    b: Arc<Fake>,
    updates: Receiver<Update>,
    changes: UnboundedSender<Changed>,
    monitor: tokio::task::JoinHandle<()>,
    servers: [tokio::task::JoinHandle<()>; 2],
}

async fn start(timing: Timing, prepare: impl FnOnce(&Fake, &Fake)) -> Home {
    let addresses = Arc::new(Mutex::new(Vec::new()));
    let fake = |id| {
        Arc::new(Fake {
            id,
            addresses: addresses.clone(),
            behaviour: Mutex::default(),
        })
    };
    let (a, b) = (fake("RINCON_A"), fake("RINCON_B"));
    prepare(&a, &b);
    let mut servers = Vec::new();
    for fake in [&a, &b] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        addresses
            .lock()
            .unwrap()
            .push(listener.local_addr().unwrap());
        let app = Router::new().fallback(answer).with_state(fake.clone());
        servers.push(tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        }));
    }
    let seed = addresses.lock().unwrap()[0];
    let (sender, updates) = channel(64);
    let (changes, changed) = unbounded_channel();
    let network = Network::new().unwrap();
    let monitor = tokio::spawn(run(network, config(seed, timing), sender, changed));
    Home {
        a,
        b,
        updates,
        changes,
        monitor,
        servers: servers.try_into().unwrap(),
    }
}

impl Home {
    /// Waits for the first update `pick` accepts.
    async fn wait_for<T>(&mut self, pick: impl Fn(Update) -> Option<T>) -> T {
        wait_for(&mut self.updates, pick).await
    }

    /// Waits until both rooms are subscribed, and the groups.
    async fn subscribed(&self) {
        let count = |fake: &Fake| fake.set(|behaviour| behaviour.callbacks.len());
        until(|| count(&self.a) == 3 && count(&self.b) == 2).await;
    }
}

async fn wait_for<T>(updates: &mut Receiver<Update>, pick: impl Fn(Update) -> Option<T>) -> T {
    timeout(SOON, async {
        loop {
            if let Some(found) = pick(updates.recv().await.unwrap()) {
                return found;
            }
        }
    })
    .await
    .expect("the update never came")
}

async fn until(done: impl Fn() -> bool) {
    timeout(SOON, async {
        while !done() {
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("it never happened");
}

fn rooms(update: Update) -> Option<Vec<Room>> {
    match update {
        Update::Rooms(rooms) => Some(rooms),
        _ => None,
    }
}

fn status(update: Update) -> Option<(DeviceId, Status, Option<u64>)> {
    match update {
        Update::Transport {
            room,
            change,
            position_ms,
        } => Some((room, change.status?, position_ms)),
        _ => None,
    }
}

fn loudness(id: &'static str, percent: u8) -> impl Fn(Update) -> Option<()> {
    move |update| match update {
        Update::Rendering { room, change } => {
            (room.as_str() == id && change.volume == Some(Volume::new(percent))).then_some(())
        }
        _ => None,
    }
}

/// Nothing is polled or renewed, so that only events count.
fn events_only() -> Timing {
    Timing {
        silence: LONG,
        renew: LONG,
        ..TIMING
    }
}

#[tokio::test]
async fn events_arrive_with_a_position() {
    let mut home = start(events_only(), |_, _| {}).await;
    assert_eq!(home.wait_for(rooms).await.len(), 2);
    home.subscribed().await;
    home.a.set(|behaviour| behaviour.status = "PAUSED_PLAYBACK");
    home.a
        .notify("AVTransport", transport("PAUSED_PLAYBACK"))
        .await;
    let (room, status, position) = home.wait_for(status).await;
    assert_eq!(room.as_str(), home.a.id);
    assert_eq!((status, position), (Status::Paused, Some(42_000)));
    home.b.turn(33).await;
    home.wait_for(loudness("RINCON_B", 33)).await;
}

#[tokio::test]
async fn a_late_event_does_not_bring_back_the_past() {
    let mut home = start(events_only(), |_, _| {}).await;
    home.subscribed().await;
    home.a
        .notify("AVTransport", transport("PAUSED_PLAYBACK"))
        .await;
    assert_eq!(home.wait_for(status).await.1, Status::Playing);
}

#[tokio::test]
async fn a_song_that_did_not_play_is_told_although_the_speaker_says_all_is_well() {
    let mut home = start(events_only(), |_, _| {}).await;
    home.subscribed().await;
    let failed = r#"<TransportState val="STOPPED"/>
        <TransportStatus val="ERROR_SONOS_STREAM_LIMIT"/>
        <TransportErrorDescription val="4,2311,Heartbeats,Spotify,x-sonos-spotify:1,,0"/>"#;
    home.a.notify("AVTransport", last_change(failed)).await;
    let failure = |update| match update {
        Update::Transport { change, .. } => change.failure,
        _ => None,
    };
    let failure = home.wait_for(failure).await;
    assert_eq!(failure.title, "Heartbeats");
    assert_eq!(failure.cause, Cause::PlaysElsewhere);
    assert_eq!(home.wait_for(status).await.1, Status::Playing);
}

#[tokio::test]
async fn an_event_counts_when_the_speaker_does_not_answer() {
    let mut home = start(events_only(), |a, _| {
        a.set(|behaviour| behaviour.position_delays = vec![LONG]);
    })
    .await;
    home.subscribed().await;
    home.a
        .notify("AVTransport", transport("PAUSED_PLAYBACK"))
        .await;
    let (_, status, position) = home.wait_for(status).await;
    assert_eq!((status, position), (Status::Paused, None));
}

#[tokio::test]
async fn a_command_shows_without_an_event() {
    let mut home = start(events_only(), |_, _| {}).await;
    home.wait_for(rooms).await;
    home.subscribed().await;
    home.b.set(|behaviour| behaviour.status = "PAUSED_PLAYBACK");
    let room = home.b.id.parse().unwrap();
    home.changes.send(Changed::Room(room)).unwrap();
    assert_eq!(home.wait_for(status).await.1, Status::Paused);
    // Starting takes a moment.
    home.b.set(|behaviour| behaviour.status = "PLAYING");
    let playing = |update| status(update).filter(|(_, status, _)| *status == Status::Playing);
    home.wait_for(playing).await;
    let together = vec![("RINCON_A", "RINCON_A"), ("RINCON_B", "RINCON_A")];
    home.a.set(|behaviour| behaviour.groups = together);
    home.changes.send(Changed::Groups).unwrap();
    let rooms = home.wait_for(rooms).await;
    assert_eq!(rooms[1].coordinator.as_str(), "RINCON_A");
}

#[tokio::test]
async fn a_change_shows_even_when_its_event_is_lost() {
    let timing = Timing {
        check: Duration::from_millis(100),
        ..events_only()
    };
    let mut home = start(timing, |_, _| {}).await;
    home.subscribed().await;
    home.b.set(|behaviour| behaviour.volume = 29);
    home.wait_for(loudness("RINCON_B", 29)).await;
}

#[tokio::test]
async fn speakers_are_told_when_nobody_listens_any_more() {
    let home = start(events_only(), |_, _| {}).await;
    home.subscribed().await;
    drop(home.updates);
    timeout(SOON, home.monitor).await.expect("ends").unwrap();
    let cancelled = |fake: &Fake| fake.set(|behaviour| behaviour.cancelled);
    assert_eq!((cancelled(&home.a), cancelled(&home.b)), (3, 2));
}

#[tokio::test]
async fn no_subscription_is_forgotten_while_it_is_made_or_renewed() {
    let delay = Duration::from_millis(300);
    let counts = |fake: &Fake| fake.set(|one| (one.callbacks.len(), one.cancelled));
    let mut home = start(events_only(), |_, b| b.set(|one| one.delay = delay)).await;
    home.wait_for(rooms).await;
    sleep(delay / 3).await;
    drop(home.updates);
    timeout(SOON, home.monitor).await.expect("ends").unwrap();
    assert_eq!(counts(&home.b), (2, 2), "while they are made");

    let home = start(TIMING, |_, _| {}).await;
    home.subscribed().await;
    home.b.set(|one| one.delay = delay);
    // Renewing takes most of the time now.
    sleep(delay).await;
    drop(home.updates);
    timeout(SOON, home.monitor).await.expect("ends").unwrap();
    assert_eq!(counts(&home.b), (2, 2), "while they are renewed");
}

#[tokio::test]
async fn turning_the_volume_asks_only_now_and_then() {
    let mut home = start(events_only(), |_, _| {}).await;
    home.wait_for(rooms).await;
    home.subscribed().await;
    let room: DeviceId = home.b.id.parse().unwrap();
    for percent in 20..60 {
        home.b.set(|behaviour| behaviour.volume = percent);
        home.changes.send(Changed::Volume(room.clone())).unwrap();
        sleep(Duration::from_millis(15)).await;
    }
    home.wait_for(loudness("RINCON_B", 59)).await;
    let looks = home.b.set(|behaviour| behaviour.looks);
    assert!(looks <= 3, "{looks}");
}

#[tokio::test]
async fn many_events_ask_only_now_and_then() {
    let timing = Timing {
        gap: Duration::from_millis(200),
        ..events_only()
    };
    let since = Instant::now();
    let mut home = start(timing, |_, _| {}).await;
    home.wait_for(rooms).await;
    home.subscribed().await;
    for percent in 20..60 {
        home.b.turn(percent).await;
        sleep(Duration::from_millis(10)).await;
    }
    home.wait_for(loudness("RINCON_B", 59)).await;
    let looks = home.b.set(|behaviour| behaviour.looks);
    // A slow computer takes longer over the same changes, and looks more often in that time.
    let most = since.elapsed().as_millis() / timing.gap.as_millis() + 3;
    assert!(looks as u128 <= most, "{looks} looks, not {most}");
}

#[tokio::test]
async fn regrouping_shows_at_once() {
    let mut home = start(events_only(), |_, _| {}).await;
    home.wait_for(rooms).await;
    home.subscribed().await;
    let together = [("RINCON_A", "RINCON_A"), ("RINCON_B", "RINCON_A")];
    home.a.regroup(&together).await;
    let rooms = home.wait_for(rooms).await;
    assert!(
        rooms
            .iter()
            .all(|room| room.coordinator.as_str() == "RINCON_A")
    );
    home.subscribed().await;
}

#[tokio::test]
async fn a_room_that_leaves_is_let_go() {
    let mut home = start(events_only(), |_, _| {}).await;
    home.wait_for(rooms).await;
    home.subscribed().await;
    home.a.regroup(&[("RINCON_A", "RINCON_A")]).await;
    assert_eq!(home.wait_for(rooms).await.len(), 1);
    until(|| home.b.set(|behaviour| behaviour.cancelled == 2)).await;
}

#[tokio::test]
async fn forged_and_broken_events_change_nothing() {
    let mut home = start(events_only(), |_, _| {}).await;
    home.wait_for(rooms).await;
    home.subscribed().await;
    let callback = home.a.set(|behaviour| behaviour.callbacks[0].1.clone());
    let forged = format!("{}/guess", callback.rsplit_once('/').unwrap().0);
    let answer = reqwest::Client::new()
        .post(forged)
        .body("<a/>")
        .send()
        .await
        .unwrap();
    assert_eq!(answer.status(), StatusCode::PRECONDITION_FAILED);
    for service in ["AVTransport", "RenderingControl", "ZoneGroupTopology"] {
        home.a.notify(service, "<broken".into()).await;
    }
    home.a.turn(5).await;
    let arrived = loudness("RINCON_A", 5);
    home.wait_for(|update| {
        assert!(
            !matches!(update, Update::Rooms(_)),
            "a broken event must not end the household"
        );
        arrived(update)
    })
    .await;
}

#[tokio::test]
async fn every_subscription_is_renewed() {
    let home = start(TIMING, |_, _| {}).await;
    let renewed = |fake: &Fake, service: &str| {
        fake.set(|behaviour| {
            let mut renewals = behaviour.renewals.iter();
            renewals.any(|(path, count)| path.contains(service) && *count >= 3)
        })
    };
    until(|| {
        renewed(&home.a, "ZoneGroupTopology")
            && SERVICES
                .iter()
                .all(|service| renewed(&home.a, service) && renewed(&home.b, service))
    })
    .await;
}

#[tokio::test]
async fn a_speaker_that_forgot_us_is_subscribed_again() {
    let mut home = start(TIMING, |_, _| {}).await;
    home.subscribed().await;
    home.b.set(|behaviour| behaviour.forgets = true);
    until(|| home.b.set(|behaviour| behaviour.callbacks.len() >= 4)).await;
    home.b.set(|behaviour| behaviour.forgets = false);
    home.b.turn(44).await;
    home.wait_for(loudness("RINCON_B", 44)).await;
}

#[tokio::test]
async fn one_refused_service_is_polled_and_tried_again() {
    let mut home = start(TIMING, |_, b| {
        b.set(|behaviour| behaviour.refuses = Some("RenderingControl"));
    })
    .await;
    until(|| home.b.set(|behaviour| !behaviour.callbacks.is_empty())).await;
    home.b.notify("AVTransport", transport("PLAYING")).await;
    home.wait_for(loudness("RINCON_B", 17)).await;
    home.b.set(|behaviour| behaviour.refuses = None);
    until(|| home.b.set(|behaviour| behaviour.callbacks.len() >= 2)).await;
    home.b.turn(44).await;
    home.wait_for(loudness("RINCON_B", 44)).await;
}

#[tokio::test]
async fn a_household_without_events_is_polled() {
    let mut home = start(TIMING, |a, b| {
        a.set(|behaviour| behaviour.refuses = Some("/"));
        b.set(|behaviour| behaviour.refuses = Some("/"));
    })
    .await;
    home.wait_for(rooms).await;
    for id in ["RINCON_A", "RINCON_B"] {
        let news = |update| status(update).filter(|(room, ..)| room.as_str() == id);
        let (_, status, position) = home.wait_for(news).await;
        assert_eq!((status, position), (Status::Playing, Some(42_000)));
    }
}

#[tokio::test]
async fn a_slow_room_is_asked_once_at_a_time_and_holds_up_nobody() {
    let mut home = start(TIMING, |_, b| {
        b.set(|behaviour| {
            behaviour.refuses = Some("/");
            behaviour.delay = Duration::from_millis(300);
        });
    })
    .await;
    home.wait_for(rooms).await;
    until(|| home.a.set(|behaviour| behaviour.callbacks.len() == 3)).await;
    until(|| home.b.set(|behaviour| behaviour.looks >= 1)).await;
    let updates = async {
        for percent in 50..60 {
            home.a.turn(percent).await;
            home.wait_for(loudness("RINCON_A", percent)).await;
        }
    };
    // Ten times 300 ms if each waited for the slow room.
    let updates = timeout(Duration::from_secs(2), updates).await;
    updates.expect("held up by the slow room");
    until(|| home.b.set(|behaviour| behaviour.looks >= 2)).await;
    assert_eq!(home.b.set(|behaviour| behaviour.most_looks_at_once), 1);
}

#[tokio::test]
async fn another_room_takes_over_when_the_first_is_gone() {
    let mut home = start(TIMING, |_, _| {}).await;
    home.wait_for(rooms).await;
    home.subscribed().await;
    home.a.set(|behaviour| {
        behaviour.refuses = Some("/");
        behaviour.forgets = true;
    });
    home.servers[0].abort();
    let groups = |behaviour: &mut Behaviour| {
        let mut callbacks = behaviour.callbacks.iter();
        callbacks.any(|(path, _)| path.contains("ZoneGroupTopology"))
    };
    until(|| home.b.set(groups)).await;
}

#[tokio::test]
async fn a_missing_household_is_reported() {
    let (sender, mut updates) = channel(8);
    let nobody = "127.0.0.1:1".parse().unwrap();
    let task = tokio::spawn(run(
        Network::new().unwrap(),
        config(
            nobody,
            Timing {
                retry: LONG,
                ..TIMING
            },
        ),
        sender,
        unbounded_channel().1,
    ));
    assert_eq!(wait_for(&mut updates, rooms).await, []);
    drop(updates);
    let at_once = Duration::from_secs(1);
    timeout(at_once, task).await.expect("stops").unwrap();
}
