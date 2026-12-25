//! The fake household.

use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
pub use std::time::{Duration, Instant};

pub use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{Form, Request, State};
use axum::http::{Response, StatusCode};
use axum::routing::{get, post};
pub use otonari_core::{
    Action, Answer, Command, Edit, Event, OutputId, PlayMode, PlaylistChange, ProfileId, Query,
    Status, Step, Volume, Within,
};
pub use otonari_engine::{Config, Engine, EngineError, Pace, Settings, Store};
use otonari_sonos::monitor::Timing;
use otonari_spotify::Endpoints;
use serde_json::{Value, json};
use tokio::sync::broadcast;

use crate::fake::{self, Fake};

pub const CLIENT: &str = "0123456789abcdef0123456789abcdef";
pub const REDIRECT: &str = "http://127.0.0.1:43821/auth/spotify/callback";
pub const OFFICE: &str = "sonos:RINCON_OFFICE";
pub const BEDROOM: &str = "sonos:RINCON_BEDROOM";
pub const COMPUTER: &str = "local";
pub const PHONE: &str = "connect:phone";
/// Starts like a JPEG.
pub const COVER: &[u8] = b"\xff\xd8\xff a cover";
/// Token and serial of each account in Sonos. `0` is the default account.
pub const LINKED: [(&str, u32, &str); 2] = [("0", 3, "Sam's Mix"), ("0a1b2c3d", 7, "Lullabies")];

#[derive(Debug, Default)]
pub struct Room {
    pub volume: u8,
    pub playing: bool,
    pub queue: Vec<String>,
    pub version: usize,
    /// Where it was asked to play from.
    pub track: String,
    /// Where the music comes from.
    pub source: String,
    /// The position in the queue, counted from 0.
    pub current: usize,
    pub mode: String,
    pub crossfade: bool,
    /// How long it still tells the old state after it was told to play or to change its mode, and
    /// since when.
    pub lag: Option<Duration>,
    pub changed: Option<Instant>,
    /// What it is slow at, and how slow.
    pub slow: Option<(&'static str, Duration)>,
    /// What it answers late although it is done, and how late.
    pub late: Option<(&'static str, Duration)>,
    /// The leader, and when the other speakers know about it.
    pub follows: Option<(&'static str, Instant)>,
}

impl Room {
    fn lags(&self) -> bool {
        let lag = self.lag.zip(self.changed);
        lag.is_some_and(|(lag, changed)| changed.elapsed() < lag)
    }
}

#[derive(Debug, Default)]
#[allow(clippy::struct_excessive_bools)]
pub struct World {
    pub rooms: BTreeMap<&'static str, Room>,
    pub addresses: BTreeMap<&'static str, SocketAddr>,
    /// Commands to speakers and devices, in order.
    pub log: Vec<String>,
    /// People whose login Spotify has ended.
    pub ended: Vec<String>,
    /// People Spotify answers nothing about devices.
    pub forbidden: Vec<String>,
    /// Paths that Spotify has no allowance left for.
    pub used_up: Vec<&'static str>,
    /// Whose account was used to read what, in order.
    pub asked: Vec<String>,
    /// People who are logged in on the phone.
    pub on_phone: Vec<String>,
    pub phone_volume: u8,
    /// Whether the phone lets others change its volume.
    pub phone_is_stubborn: bool,
    pub phone_plays: bool,
    pub phone_is_paused: bool,
    /// The part of Spotify's path that is slow, and how slow.
    pub slow_spotify: Option<(&'static str, Duration)>,
    /// People who are logged in on this computer.
    pub on_computer: Vec<String>,
    /// What Spotify can start there.
    pub computer: Option<(Arc<Mutex<fake::World>>, broadcast::Sender<Value>)>,
    /// Whether Spotify fails to tell what a link leads to.
    pub links_are_down: bool,
    /// Whether starting music seems to fail.
    pub cannot_start: bool,
    /// Whether Sonos plays everything from the default account.
    pub default_account_only: bool,
    /// Whether Sonos refuses playlists.
    pub private_lists: bool,
    pub subscribed: usize,
    /// Which room tells whom about its music.
    pub listeners: Vec<(&'static str, String)>,
    pub cancelled: usize,
    /// How many covers the rooms were asked for.
    pub covers: usize,
}

pub type Shared = Arc<Mutex<World>>;

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('"', "&quot;")
}

fn groups(world: &World) -> String {
    let groups: Vec<_> = world
        .rooms
        .iter()
        .map(|(id, room)| {
            let known = room.follows.filter(|(_, from)| *from <= Instant::now());
            let leader = known.map_or(*id, |(leader, _)| leader);
            let address = world.addresses[id];
            let name = id.trim_start_matches("RINCON_");
            format!(
                r#"<ZoneGroup Coordinator="{leader}"><ZoneGroupMember UUID="{id}"
                   ZoneName="{name}" Location="http://{address}/x"/></ZoneGroup>"#
            )
        })
        .collect();
    let state = format!(
        "<ZoneGroupState><ZoneGroups>{}</ZoneGroups></ZoneGroupState>",
        groups.concat()
    );
    format!("<ZoneGroupState>{}</ZoneGroupState>", escape(&state))
}

fn favorites() -> String {
    let items = LINKED.map(|(token, _, title)| {
        let desc = format!("SA_RINCON2311_X_#Svc2311-{token}-Token");
        let metadata = format!("<DIDL-Lite><item><desc>{desc}</desc></item></DIDL-Lite>");
        format!(
            "<item><title>{title}</title><resMD>{}</resMD></item>",
            escape(&metadata)
        )
    });
    format!("<DIDL-Lite>{}</DIDL-Lite>", items.concat())
}

async fn sonos(state: State<(&'static str, Shared)>, request: Request<Body>) -> Response<Body> {
    let late = {
        let (id, world) = &state.0;
        world.lock().unwrap().rooms[id].late
    };
    let action = request.headers().get("SOAPACTION").cloned();
    let answer = answer(state, request).await;
    let is_late = |late: &str| action.is_some_and(|action| action.to_str().unwrap().contains(late));
    if let Some((_, delay)) = late.filter(|(late, _)| is_late(late)) {
        tokio::time::sleep(delay).await;
    }
    answer
}

#[allow(clippy::too_many_lines)]
async fn answer(
    State((id, world)): State<(&'static str, Shared)>,
    request: Request,
) -> Response<Body> {
    let refused = |status| {
        Response::builder()
            .status(status)
            .body(Body::empty())
            .unwrap()
    };
    if request.uri().path() == "/getaa" {
        world.lock().unwrap().covers += 1;
        return Response::new(Body::from(COVER));
    }
    let (parts, body) = request.into_parts();
    match parts.method.as_str() {
        "SUBSCRIBE" => {
            let mut world = world.lock().unwrap();
            world.subscribed += 1;
            if parts.uri.path().contains("AVTransport") {
                let callback = parts.headers["CALLBACK"].to_str().unwrap();
                let callback = callback.trim_matches(['<', '>']).to_owned();
                world.listeners.push((id, callback));
            }
            let answer = Response::builder().header("SID", "uuid:1");
            return answer.body(Body::empty()).unwrap();
        }
        "UNSUBSCRIBE" => {
            world.lock().unwrap().cancelled += 1;
            return Response::new(Body::empty());
        }
        _ => {}
    }
    let Some(action) = parts.headers.get("SOAPACTION") else {
        return refused(StatusCode::SERVICE_UNAVAILABLE);
    };
    let action = action.to_str().unwrap().trim_matches('"');
    let action = action.split_once('#').unwrap().1;
    let body = String::from_utf8(to_bytes(body, 1_000_000).await.unwrap().to_vec()).unwrap();
    let argument = |name: &str| {
        let (_, rest) = body.split_once(&format!("<{name}>")).unwrap_or_default();
        rest.split_once("</").map_or("", |(value, _)| value)
    };
    let slow = world.lock().unwrap().rooms[id].slow;
    if let Some((_, delay)) = slow.filter(|(slow, _)| *slow == action) {
        tokio::time::sleep(delay).await;
    }
    let mut world = world.lock().unwrap();
    if action == "GetZoneGroupState" {
        return Response::new(Body::from(groups(&world)));
    }
    let ids: Vec<&'static str> = world.rooms.keys().copied().collect();
    let known = |uri: &str| uri.split_once("sn=").map(|(_, sn)| sn.to_owned());
    let mut line = None;
    let default_only = world.default_account_only;
    let private_lists = world.private_lists;
    let room = world.rooms.get_mut(id).unwrap();
    let answer = match action {
        "GetTransportInfo" => {
            let state = match room.playing {
                true if room.lags() => "TRANSITIONING",
                true => "PLAYING",
                false => "STOPPED",
            };
            format!("<CurrentTransportState>{state}</CurrentTransportState>")
        }
        "GetTransportSettings" if room.mode.is_empty() || room.lags() => {
            "<PlayMode>NORMAL</PlayMode>".into()
        }
        "GetTransportSettings" => format!("<PlayMode>{}</PlayMode>", room.mode),
        "GetCrossfadeMode" => {
            let mode = u8::from(room.crossfade);
            format!("<CrossfadeMode>{mode}</CrossfadeMode>")
        }
        "GetMediaInfo" => format!("<CurrentURI>{}</CurrentURI>", room.source),
        "GetPositionInfo" if room.source.starts_with("x-rincon-mp3radio") => {
            "<Track>1</Track>".into()
        }
        "GetPositionInfo" => {
            let uri = room
                .queue
                .get(room.current)
                .map(|uri| escape(uri))
                .unwrap_or_default();
            let track = room.current + 1;
            let song = "<DIDL-Lite><item><title>Track</title></item></DIDL-Lite>";
            let song = if uri.is_empty() { "" } else { song };
            format!(
                "<Track>{track}</Track><TrackURI>{uri}</TrackURI><RelTime>0:00:01</RelTime>\
                 <TrackMetaData>{}</TrackMetaData>",
                escape(song)
            )
        }
        "GetVolume" => format!("<CurrentVolume>{}</CurrentVolume>", room.volume),
        "GetMute" => "<CurrentMute>0</CurrentMute>".into(),
        "Browse" => {
            let didl = if argument("ObjectID") == "FV:2" {
                favorites()
            } else {
                let start = argument("StartingIndex").parse().unwrap();
                let rows = room.queue.iter().skip(start);
                let rows = rows.map(|uri| format!("<item><res>{}</res></item>", escape(uri)));
                format!(
                    "<DIDL-Lite>{}</DIDL-Lite>",
                    rows.collect::<Vec<_>>().concat()
                )
            };
            format!(
                "<Result>{}</Result><TotalMatches>{}</TotalMatches><UpdateID>{}</UpdateID>",
                escape(&didl),
                room.queue.len(),
                room.version
            )
        }
        "AddMultipleURIsToQueue" => {
            let uris = argument("EnqueuedURIs").replace("&amp;", "&");
            let token = LINKED
                .iter()
                .find(|(token, ..)| body.contains(&format!("-{token}-Token")))
                .filter(|_| !default_only)
                .unwrap_or(&LINKED[0]);
            let first: usize = argument("DesiredFirstTrackNumberEnqueued").parse().unwrap();
            let uris: Vec<_> = uris.split(' ').collect();
            let has_list = uris[0].starts_with("x-rincon-cpcontainer:1006206c");
            if has_list && private_lists {
                return refused(StatusCode::INTERNAL_SERVER_ERROR);
            }
            let inside = ['a', 'b', 'c'].map(|letter| {
                let uri = uri("track", letter).replace(':', "%3a");
                format!("x-sonos-spotify:{uri}?sid=9&sn=0")
            });
            let uris = if has_list {
                inside.iter().map(String::as_str).collect()
            } else {
                uris
            };
            for (index, uri) in uris.iter().enumerate() {
                let uri = uri.split("sn=").next().unwrap();
                room.queue
                    .insert(first - 1 + index, format!("{uri}sn={}", token.1));
            }
            room.version += 1;
            format!(
                "<FirstTrackNumberEnqueued>{first}</FirstTrackNumberEnqueued>\
                 <NumTracksAdded>{}</NumTracksAdded><NewQueueLength>{}</NewQueueLength>\
                 <NewUpdateID>{}</NewUpdateID>",
                uris.len(),
                room.queue.len(),
                room.version
            )
        }
        "RemoveTrackRangeFromQueue" => {
            if argument("UpdateID") != room.version.to_string() {
                return refused(StatusCode::INTERNAL_SERVER_ERROR);
            }
            let first: usize = argument("StartingIndex").parse().unwrap();
            let count: usize = argument("NumberOfTracks").parse().unwrap();
            room.queue.drain(first - 1..first - 1 + count);
            room.version += 1;
            format!("<NewUpdateID>{}</NewUpdateID>", room.version)
        }
        "ReorderTracksInQueue" => {
            if argument("UpdateID") != room.version.to_string() {
                return refused(StatusCode::INTERNAL_SERVER_ERROR);
            }
            let from: usize = argument("StartingIndex").parse().unwrap();
            let before: usize = argument("InsertBefore").parse().unwrap();
            let moved = room.queue.remove(from - 1);
            let to = if before > from {
                before - 2
            } else {
                before - 1
            };
            room.queue.insert(to, moved);
            room.version += 1;
            String::new()
        }
        "SetAVTransportURI" => {
            let uri = argument("CurrentURI");
            uri.clone_into(&mut room.source);
            if let Some(leader) = uri.strip_prefix("x-rincon:") {
                let known_from = Instant::now() + Duration::from_millis(100);
                let leader = ids.into_iter().find(|id| *id == leader).unwrap();
                room.follows = Some((leader, known_from));
                line = Some(format!("joins {leader}"));
            }
            String::new()
        }
        "Seek" => {
            argument("Target").clone_into(&mut room.track);
            room.current = room
                .track
                .parse()
                .map_or(room.current, |track: usize| track - 1);
            String::new()
        }
        "Next" if room.current + 1 >= room.queue.len() => {
            let reason = "<Envelope><Body><Fault><detail><UPnPError><errorCode>711</errorCode>\
                          </UPnPError></detail></Fault></Body></Envelope>";
            let answer = Response::builder().status(StatusCode::INTERNAL_SERVER_ERROR);
            return answer.body(Body::from(reason)).unwrap();
        }
        "Next" => {
            room.current += 1;
            line = Some("Next".into());
            String::new()
        }
        "SetPlayMode" => {
            argument("NewPlayMode").clone_into(&mut room.mode);
            room.changed = Some(Instant::now());
            line = Some(action.to_owned());
            String::new()
        }
        "SetCrossfadeMode" => {
            room.crossfade = argument("CrossfadeMode") == "1";
            line = Some(action.to_owned());
            String::new()
        }
        "Play" => {
            room.playing = true;
            room.changed = Some(Instant::now());
            let account = room.queue.first().and_then(|uri| known(uri));
            line = Some(format!("plays from {}", account.unwrap_or_default()));
            String::new()
        }
        "Pause" if !room.playing => {
            let reason = "<Envelope><Body><Fault><detail><UPnPError><errorCode>701</errorCode>\
                          </UPnPError></detail></Fault></Body></Envelope>";
            let answer = Response::builder().status(StatusCode::INTERNAL_SERVER_ERROR);
            return answer.body(Body::from(reason)).unwrap();
        }
        "Pause" => {
            room.playing = false;
            line = Some("Pause".into());
            String::new()
        }
        "SetVolume" => {
            room.volume = argument("DesiredVolume").parse().unwrap();
            line = Some(format!("volume {}", room.volume));
            String::new()
        }
        "BecomeCoordinatorOfStandaloneGroup" => {
            room.follows = None;
            line = Some(action.to_owned());
            // The first of the others goes on with a copy of the queue.
            let music = (room.queue.clone(), room.current, room.source.clone());
            // It stops what is still loading.
            let was_playing = room.playing && !room.lags();
            let follows = |other: &Room| other.follows.is_some_and(|(leader, _)| leader == id);
            let heir = ids.into_iter().find(|other| follows(&world.rooms[other]));
            if let Some(heir) = heir {
                world.rooms.get_mut(id).unwrap().playing = false;
                for other in world.rooms.values_mut().filter(|other| follows(other)) {
                    other.follows = Some((heir, Instant::now()));
                }
                let heir = world.rooms.get_mut(heir).unwrap();
                heir.follows = None;
                (heir.queue, heir.current, heir.source) = music;
                heir.playing = was_playing;
                heir.version += 100;
            }
            let heir = heir.unwrap_or_default();
            format!("<DelegatedGroupCoordinatorID>{heir}</DelegatedGroupCoordinatorID>")
        }
        _ => {
            line = Some(action.to_owned());
            String::new()
        }
    };
    if let Some(line) = line {
        world.log.push(format!("{id} {line}"));
    }
    Response::new(Body::from(format!(
        "<Envelope><Body><R>{answer}</R></Body></Envelope>"
    )))
}

/// The login code is the person's name, and so is every token.
async fn token(
    State(world): State<Shared>,
    Form(form): Form<HashMap<String, String>>,
) -> Response<Body> {
    let person = form.get("code").or(form.get("refresh_token")).unwrap();
    // Time for something else to happen meanwhile.
    if form.contains_key("refresh_token") || person.starts_with("slow") {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    if world.lock().unwrap().ended.contains(person) {
        return Response::builder()
            .status(400)
            .body(Body::from(r#"{"error":"invalid_grant"}"#))
            .unwrap();
    }
    let tokens = json!({"access_token": person, "expires_in": 3600, "refresh_token": person});
    Response::new(Body::from(tokens.to_string()))
}

fn track(letter: char) -> Value {
    let uri = format!("spotify:track:{}", letter.to_string().repeat(22));
    json!({"uri": uri, "name": "Track", "artists": [], "duration_ms": 1000})
}

async fn link(State(world): State<Shared>) -> Response<Body> {
    let status = if world.lock().unwrap().links_are_down {
        503
    } else {
        200
    };
    let shared = json!({"title": "By Spotify"}).to_string();
    let answer = Response::builder().status(status);
    answer.body(Body::from(shared)).unwrap()
}

async fn spotify(State(world): State<Shared>, request: Request) -> Response<Body> {
    let person = request.headers()["authorization"].to_str().unwrap();
    let person = person.trim_start_matches("Bearer ").to_owned();
    let slow = world.lock().unwrap().slow_spotify;
    if let Some((_, delay)) = slow.filter(|(slow, _)| request.uri().path().contains(slow)) {
        tokio::time::sleep(delay).await;
    }
    let mut world = world.lock().unwrap();
    if world.ended.contains(&person) {
        return Response::builder().status(401).body(Body::empty()).unwrap();
    }
    let path = request.uri().path().trim_start_matches("/v1").to_owned();
    if request.method() != "GET" {
        let query = request.uri().query().unwrap_or_default();
        if let Some((_, volume)) = query.split_once("volume_percent=") {
            if world.phone_is_stubborn {
                return Response::builder().status(403).body(Body::empty()).unwrap();
            }
            world.phone_volume = volume.parse().unwrap();
        }
        if world.cannot_start && path.ends_with("/play") {
            return Response::builder().status(502).body(Body::empty()).unwrap();
        }
        if query.contains(fake::DEVICE)
            && let Some((computer, events)) = &world.computer
        {
            fake::tell(computer, events, |computer| {
                computer.active = true;
                computer.status = "playing";
            });
        }
        world.log.push(format!("{person}: {path}?{query}"));
        if path.starts_with("/playlists/") {
            return Response::new(Body::from(json!({"snapshot_id": "v2"}).to_string()));
        }
        return Response::builder().status(204).body(Body::empty()).unwrap();
    }
    world.asked.push(format!("{person}: {path}"));
    if world.used_up.contains(&path.as_str()) {
        let answer = Response::builder().status(429).header("Retry-After", 2600);
        let reason = json!({"error": {"reason": "QUOTA_EXCEEDED"}});
        return answer.body(Body::from(reason.to_string())).unwrap();
    }
    let volume = world.phone_volume;
    let device = |id: &str, name: &str| json!({"id": id, "name": name, "volume_percent": volume});
    let playlist = format!("spotify:playlist:{}", "p".repeat(22));
    let title = if person == "sam" {
        "Sam's Mix"
    } else {
        "Lullabies"
    };
    let artist = format!("spotify:artist:{}", "r".repeat(22));
    let answer = match path.as_str() {
        "/me" => json!({"id": person}),
        "/me/playlists" => json!({"items": [{"uri": playlist, "name": title}]}),
        "/me/albums" => json!({"items": []}),
        "/me/tracks" => json!({"items": [{"track": track('a')}], "next": "more"}),
        "/search" => {
            json!({"tracks": {"items": [track('a')]}, "albums": {"items": []},
                "artists": {"items": [{"uri": artist, "name": "Artist"}]},
                "playlists": {"items": [null, {"uri": playlist, "name": title}]}})
        }
        "/me/top/tracks" => json!({"items": [track('t')]}),
        "/me/top/artists" => json!({"items": [{"uri": artist, "name": "Artist"}]}),
        "/me/player/recently-played" => json!({"items": [{"track": track('r')}]}),
        "/me/player/devices" if world.forbidden.contains(&person) => {
            return Response::builder().status(403).body(Body::empty()).unwrap();
        }
        "/me/player/devices" => {
            let mut devices = Vec::new();
            if world.on_phone.contains(&person) {
                devices.extend([device("phone", "Phone"), device("speaker", "OFFICE")]);
            }
            if world.on_computer.contains(&person) {
                devices.push(device(fake::DEVICE, "Otonari"));
            }
            json!({"devices": devices})
        }
        "/me/player" if world.phone_plays && world.on_phone.contains(&person) => {
            let plays = !world.phone_is_paused;
            json!({"device": device("phone", "Phone"), "is_playing": plays, "item": track('a')})
        }
        "/me/player" => return Response::builder().status(204).body(Body::empty()).unwrap(),
        "/artists/rrrrrrrrrrrrrrrrrrrrrr/albums" => {
            let album = format!("spotify:album:{}", "l".repeat(22));
            json!({"items": [{"uri": album, "name": "Album"}]})
        }
        "/playlists/pppppppppppppppppppppp" => {
            json!({"snapshot_id": "v1", "owner": {"id": "sam"}, "collaborative": false})
        }
        "/playlists/pppppppppppppppppppppp/items" => {
            json!({"items": [{"item": track('a')}, {"item": track('b')}]})
        }
        _ => panic!("nobody should ask for {path}"),
    };
    Response::new(Body::from(answer.to_string()))
}

pub async fn serve(app: Router) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    address
}

pub struct Home {
    pub engine: Engine,
    pub world: Shared,
    pub config: Config,
    pub directory: tempfile::TempDir,
    /// It plays only after `play_here`.
    pub computer: Fake,
}

pub fn output(id: &str) -> OutputId {
    id.parse().unwrap()
}

pub fn profile(id: &str) -> ProfileId {
    id.parse().unwrap()
}

impl Home {
    pub async fn new() -> Self {
        let world = Shared::new(Mutex::new(World {
            on_phone: vec!["sam".into()],
            phone_volume: 80,
            ..World::default()
        }));
        for (id, volume) in [("RINCON_OFFICE", 20), ("RINCON_BEDROOM", 60)] {
            let app = Router::new()
                .fallback(sonos)
                .with_state((id, world.clone()));
            let address = serve(app).await;
            let mut world = world.lock().unwrap();
            world.addresses.insert(id, address);
            let room = Room {
                volume,
                ..Room::default()
            };
            world.rooms.insert(id, room);
        }
        let app = Router::new()
            .route("/api/token", post(token))
            .route("/open/oembed", get(link))
            .fallback(spotify)
            .with_state(world.clone());
        let address = serve(app).await;
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let mut settings = Settings::default();
        let office = world.lock().unwrap().addresses["RINCON_OFFICE"];
        settings.sonos.speakers = vec![office];
        store.save_settings(&settings).unwrap();
        let computer = Fake::new("sam");
        world.lock().unwrap().computer = Some((computer.share(), computer.events()));
        let config = Config {
            store,
            local: Some(computer.config()),
            spotify: Endpoints {
                accounts: format!("http://{address}"),
                api: format!("http://{address}/v1"),
                open: format!("http://{address}/open"),
            },
            sonos: Timing {
                silence: Duration::from_millis(20),
                poll: Duration::from_millis(20),
                check: Duration::from_millis(20),
                gap: Duration::from_millis(1),
                renew: Duration::from_secs(60),
                retry: Duration::from_millis(20),
            },
            network: None,
            cache: None,
            pace: Pace {
                first: Duration::from_millis(100),
                between: Duration::from_millis(10),
            },
        };
        let home = Self {
            engine: Engine::start(config.clone()).unwrap(),
            world,
            config,
            directory,
            computer,
        };
        home.until(|state| {
            let volume = |id| state.outputs().get(&output(id)).map(|room| room.volume);
            volume(OFFICE) == Some(Volume::new(20)) && volume(BEDROOM) == Some(Volume::new(60))
        })
        .await;
        home
    }

    /// With Sam and the kids logged in and linked. The bedroom belongs to the kids.
    pub async fn set_up() -> Self {
        let home = Self::new().await;
        let engine = &home.engine;
        engine.set_client_id(CLIENT.parse().unwrap()).unwrap();
        for (name, serial) in [("Sam", 3), ("Kids", 7)] {
            let id = engine.add_person(name).unwrap();
            home.log_in(&id, id.as_str()).await.unwrap();
            engine.link_sonos(&id, serial).await.unwrap();
        }
        let kids = profile("kids");
        engine
            .set_room_owner(&output(BEDROOM), Some(&kids))
            .await
            .unwrap();
        engine
            .set_volume_cap(&kids, Some(Volume::new(25)))
            .await
            .unwrap();
        home.turn("RINCON_BEDROOM", 60);
        home.world.lock().unwrap().log.clear();
        home
    }

    pub async fn log_in(&self, id: &ProfileId, account: &str) -> Result<ProfileId, EngineError> {
        let url = self.engine.begin_login(id, REDIRECT)?;
        let mut query = url.query_pairs();
        let (_, state) = query.find(|(key, _)| key == "state").unwrap();
        self.engine
            .finish_login(&format!("code={account}&state={state}"))
            .await
    }

    pub async fn until(&self, done: impl Fn(&otonari_core::State) -> bool) {
        let wait = async {
            while !done(&self.engine.state()) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(5), wait)
            .await
            .expect("it never happened");
    }

    pub async fn execute(&self, id: &str, action: Action) -> Result<(), EngineError> {
        let command = Command::new(output(id), action).unwrap();
        self.engine.execute(&command).await
    }

    pub async fn play(&self, id: &str, media: &str, who: Option<&str>) -> Result<(), EngineError> {
        let media = vec![media.parse().unwrap()].try_into().unwrap();
        let action = Action::Play {
            media,
            profile: who.map(profile),
            mode: PlayMode::Now,
            within: None,
        };
        self.execute(id, action).await
    }

    pub async fn queue(&self, id: &str, who: &str, mode: PlayMode) -> Result<(), EngineError> {
        let media = vec![uri("track", 'b').parse().unwrap()];
        let action = Action::Play {
            media: media.try_into().unwrap(),
            profile: Some(profile(who)),
            mode,
            within: None,
        };
        self.execute(id, action).await
    }

    /// Changes a room's volume as with the buttons on the speaker.
    pub fn turn(&self, room: &str, volume: u8) {
        self.world
            .lock()
            .unwrap()
            .rooms
            .get_mut(room)
            .unwrap()
            .volume = volume;
    }

    /// Has `room` say that Spotify did not let it play `title`.
    pub async fn refuse(&self, room: &str, title: &str) {
        let listener = {
            let world = self.world.lock().unwrap();
            let mut listeners = world.listeners.iter().rev();
            listeners.find(|(id, _)| *id == room).unwrap().1.clone()
        };
        let change = format!(
            r#"<Event><TransportStatus val="ERROR_ACCESS_DENIED"/>
               <TransportErrorDescription val="4,2311,{title},Spotify,x-sonos-spotify:1,,0"/></Event>"#
        );
        let body = format!("<e><LastChange>{}</LastChange></e>", escape(&change));
        let notify = reqwest::Client::new().request("NOTIFY".parse().unwrap(), listener);
        notify.body(body).send().await.unwrap();
    }

    pub async fn phone(&self, present: bool) {
        self.world.lock().unwrap().on_phone = if present {
            vec!["kids".into(), "sam".into()]
        } else {
            Vec::new()
        };
        let _events = self.engine.subscribe();
        self.until(|state| state.outputs().contains_key(&output(PHONE)) == present)
            .await;
    }

    pub fn login_file(&self, who: &str) -> std::path::PathBuf {
        self.directory.path().join(format!("logins/{who}.json"))
    }

    pub fn log(&self) -> Vec<String> {
        std::mem::take(&mut self.world.lock().unwrap().log)
    }
}

pub fn uri(kind: &str, letter: char) -> String {
    format!("spotify:{kind}:{}", letter.to_string().repeat(22))
}
