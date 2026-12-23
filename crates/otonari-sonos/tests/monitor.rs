//! Follows a fake household of two rooms. Each has its own address, so it can fail on its own.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{Request, Response, StatusCode};
use otonari_core::{DeviceId, Status, Volume};
use otonari_sonos::Network;
use otonari_sonos::monitor::{Config, Timing, Update, run};
use otonari_sonos::topology::Room;
use tokio::sync::mpsc::{Receiver, channel};
use tokio::time::{sleep, timeout};

const SOON: Duration = Duration::from_secs(5);
const LONG: Duration = Duration::from_secs(60);
const SERVICES: [&str; 2] = ["AVTransport", "RenderingControl"];

#[derive(Debug, Default)]
struct Behaviour {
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
            let values = match action {
                "GetZoneGroupState" => return Response::new(Body::from(fake.groups(&BOTH))),
                "GetTransportInfo" => "<CurrentTransportState>PLAYING</CurrentTransportState>",
                "GetTransportSettings" => "<PlayMode>NORMAL</PlayMode>",
                "GetPositionInfo" => "<TrackURI/><TrackMetaData/><RelTime>0:00:42</RelTime>",
                "GetVolume" => "<CurrentVolume>17</CurrentVolume>",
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
    tokio::spawn(run(Network::new().unwrap(), config(seed, timing), sender));
    Home {
        a,
        b,
        updates,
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
    home.a
        .notify("AVTransport", transport("PAUSED_PLAYBACK"))
        .await;
    let (room, status, position) = home.wait_for(status).await;
    assert_eq!(room.as_str(), home.a.id);
    assert_eq!((status, position), (Status::Paused, Some(42_000)));
    home.b.notify("RenderingControl", volume(33)).await;
    home.wait_for(loudness("RINCON_B", 33)).await;
}

#[tokio::test]
async fn events_stay_in_order_when_the_first_takes_longer() {
    let mut home = start(events_only(), |a, _| {
        a.set(|behaviour| behaviour.position_delays = vec![Duration::from_millis(300)]);
    })
    .await;
    home.subscribed().await;
    home.a.notify("AVTransport", transport("PLAYING")).await;
    home.a
        .notify("AVTransport", transport("PAUSED_PLAYBACK"))
        .await;
    assert_eq!(home.wait_for(status).await.1, Status::Playing);
    assert_eq!(home.wait_for(status).await.1, Status::Paused);
}

#[tokio::test]
async fn regrouping_shows_at_once() {
    let mut home = start(events_only(), |_, _| {}).await;
    home.wait_for(rooms).await;
    home.subscribed().await;
    let grouped = home
        .a
        .groups(&[("RINCON_A", "RINCON_A"), ("RINCON_B", "RINCON_A")]);
    home.a.notify("ZoneGroupTopology", grouped).await;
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
    let alone = home.a.groups(&[("RINCON_A", "RINCON_A")]);
    home.a.notify("ZoneGroupTopology", alone).await;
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
    home.a.notify("RenderingControl", volume(5)).await;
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
    home.b.notify("RenderingControl", volume(44)).await;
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
    home.b.notify("RenderingControl", volume(44)).await;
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
            home.a.notify("RenderingControl", volume(percent)).await;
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
    let task = tokio::spawn(run(Network::new().unwrap(), config(nobody, TIMING), sender));
    assert_eq!(wait_for(&mut updates, rooms).await, []);
    drop(updates);
    timeout(SOON, task).await.expect("stops").unwrap();
}
