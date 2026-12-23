//! Runs the engine in a fake household: two rooms, two Spotify accounts and a phone.

use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{Form, Request, State};
use axum::http::{Response, StatusCode};
use axum::routing::post;
use otonari_core::{
    Action, Answer, Command, Event, OutputId, PlayMode, ProfileId, Query, Status, Volume,
};
use otonari_engine::{Config, Engine, EngineError, Settings, Store};
use otonari_sonos::monitor::Timing;
use otonari_spotify::Endpoints;
use serde_json::{Value, json};

const CLIENT: &str = "0123456789abcdef0123456789abcdef";
const REDIRECT: &str = "http://127.0.0.1:43821/auth/spotify/callback";
const OFFICE: &str = "sonos:RINCON_OFFICE";
const BEDROOM: &str = "sonos:RINCON_BEDROOM";
const PHONE: &str = "connect:phone";
/// Token and serial of each account in Sonos. `0` is the default account.
const LINKED: [(&str, u32, &str); 2] = [("0", 3, "Sam's Mix"), ("0a1b2c3d", 7, "Lullabies")];

#[derive(Debug, Default)]
struct Room {
    volume: u8,
    playing: bool,
    queue: Vec<String>,
    version: usize,
    /// Where the music comes from.
    source: String,
    /// What it is slow at, and how slow.
    slow: Option<(&'static str, Duration)>,
    /// The leader, and when the other speakers know about it.
    follows: Option<(&'static str, Instant)>,
}

#[derive(Debug, Default)]
struct World {
    rooms: BTreeMap<&'static str, Room>,
    addresses: BTreeMap<&'static str, SocketAddr>,
    /// Commands to speakers and devices, in order.
    log: Vec<String>,
    /// People whose login Spotify has ended.
    ended: Vec<String>,
    /// People Spotify answers nothing about devices.
    forbidden: Vec<String>,
    /// People who are logged in on the phone.
    on_phone: Vec<String>,
    phone_volume: u8,
    /// Whether the phone lets others change its volume.
    phone_is_stubborn: bool,
    phone_plays: bool,
    phone_is_paused: bool,
}

type Shared = Arc<Mutex<World>>;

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

#[allow(clippy::too_many_lines)]
async fn sonos(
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
        return Response::new(Body::from("a cover"));
    }
    let (parts, body) = request.into_parts();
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
    let room = world.rooms.get_mut(id).unwrap();
    let answer = match action {
        "GetTransportInfo" => {
            let state = if room.playing { "PLAYING" } else { "STOPPED" };
            format!("<CurrentTransportState>{state}</CurrentTransportState>")
        }
        "GetTransportSettings" => "<PlayMode>NORMAL</PlayMode>".into(),
        "GetMediaInfo" => format!("<CurrentURI>{}</CurrentURI>", room.source),
        "GetPositionInfo" if room.source.starts_with("x-rincon-mp3radio") => {
            "<Track>1</Track>".into()
        }
        "GetPositionInfo" => {
            let uri = room
                .queue
                .first()
                .map(|uri| escape(uri))
                .unwrap_or_default();
            format!("<Track>1</Track><TrackURI>{uri}</TrackURI><RelTime>0:00:01</RelTime>")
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
                .unwrap_or(&LINKED[0]);
            let first: usize = argument("DesiredFirstTrackNumberEnqueued").parse().unwrap();
            let uris: Vec<_> = uris.split(' ').collect();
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
        "Seek" => String::new(),
        "Play" => {
            room.playing = true;
            let account = room.queue.first().and_then(|uri| known(uri));
            line = Some(format!("plays from {}", account.unwrap_or_default()));
            String::new()
        }
        "SetVolume" => {
            room.volume = argument("DesiredVolume").parse().unwrap();
            line = Some(format!("volume {}", room.volume));
            String::new()
        }
        _ => {
            if action == "BecomeCoordinatorOfStandaloneGroup" {
                room.follows = None;
            }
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

async fn spotify(State(world): State<Shared>, request: Request) -> Response<Body> {
    let person = request.headers()["authorization"].to_str().unwrap();
    let person = person.trim_start_matches("Bearer ").to_owned();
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
        world.log.push(format!("{person}: {path}?{query}"));
        return Response::builder().status(204).body(Body::empty()).unwrap();
    }
    let volume = world.phone_volume;
    let device = |id: &str, name: &str| json!({"id": id, "name": name, "volume_percent": volume});
    let playlist = format!("spotify:playlist:{}", "p".repeat(22));
    let title = if person == "sam" {
        "Sam's Mix"
    } else {
        "Lullabies"
    };
    let answer = match path.as_str() {
        "/me" => json!({"id": person}),
        "/me/playlists" => json!({"items": [{"uri": playlist, "name": title}]}),
        "/me/albums" => json!({"items": []}),
        "/me/player/recently-played" => json!({"items": [{"track": track('r')}]}),
        "/me/player/devices" if world.forbidden.contains(&person) => {
            return Response::builder().status(403).body(Body::empty()).unwrap();
        }
        "/me/player/devices" if world.on_phone.contains(&person) => {
            json!({"devices": [device("phone", "Phone"), device("speaker", "OFFICE")]})
        }
        "/me/player/devices" => json!({"devices": []}),
        "/me/player" if world.phone_plays && world.on_phone.contains(&person) => {
            let plays = !world.phone_is_paused;
            json!({"device": device("phone", "Phone"), "is_playing": plays, "item": track('a')})
        }
        "/me/player" => return Response::builder().status(204).body(Body::empty()).unwrap(),
        "/artists/rrrrrrrrrrrrrrrrrrrrrr/albums" => {
            let album = format!("spotify:album:{}", "l".repeat(22));
            json!({"items": [{"uri": album, "name": "Album"}]})
        }
        "/playlists/pppppppppppppppppppppp/items" => {
            json!({"items": [{"item": track('a')}, {"item": track('b')}]})
        }
        _ => panic!("nobody should ask for {path}"),
    };
    Response::new(Body::from(answer.to_string()))
}

async fn serve(app: Router) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    address
}

struct Home {
    engine: Engine,
    world: Shared,
    config: Config,
    directory: tempfile::TempDir,
}

fn output(id: &str) -> OutputId {
    id.parse().unwrap()
}

fn profile(id: &str) -> ProfileId {
    id.parse().unwrap()
}

impl Home {
    async fn new() -> Self {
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
            .fallback(spotify)
            .with_state(world.clone());
        let address = serve(app).await;
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).unwrap();
        let mut settings = Settings::default();
        let office = world.lock().unwrap().addresses["RINCON_OFFICE"];
        settings.sonos.speakers = vec![office];
        store.save_settings(&settings).unwrap();
        let config = Config {
            store,
            spotify: Endpoints {
                accounts: format!("http://{address}"),
                api: format!("http://{address}/v1"),
            },
            sonos: Timing {
                silence: Duration::from_millis(20),
                poll: Duration::from_millis(20),
                renew: Duration::from_secs(60),
                retry: Duration::from_millis(20),
            },
        };
        let home = Self {
            engine: Engine::start(config.clone()).unwrap(),
            world,
            config,
            directory,
        };
        home.until(|state| {
            let volume = |id| state.outputs().get(&output(id)).map(|room| room.volume);
            volume(OFFICE) == Some(Volume::new(20)) && volume(BEDROOM) == Some(Volume::new(60))
        })
        .await;
        home
    }

    /// With Sam and the kids logged in and linked. The bedroom belongs to the kids.
    async fn set_up() -> Self {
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

    async fn log_in(&self, id: &ProfileId, account: &str) -> Result<ProfileId, EngineError> {
        let url = self.engine.begin_login(id, REDIRECT)?;
        let mut query = url.query_pairs();
        let (_, state) = query.find(|(key, _)| key == "state").unwrap();
        self.engine
            .finish_login(&format!("code={account}&state={state}"))
            .await
    }

    async fn until(&self, done: impl Fn(&otonari_core::State) -> bool) {
        let wait = async {
            while !done(&self.engine.state()) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(5), wait)
            .await
            .expect("it never happened");
    }

    async fn execute(&self, id: &str, action: Action) -> Result<(), EngineError> {
        let command = Command::new(output(id), action).unwrap();
        self.engine.execute(&command).await
    }

    async fn play(&self, id: &str, media: &str, who: Option<&str>) -> Result<(), EngineError> {
        let media = vec![media.parse().unwrap()].try_into().unwrap();
        let action = Action::Play {
            media,
            profile: who.map(profile),
            mode: PlayMode::Now,
        };
        self.execute(id, action).await
    }

    async fn queue(&self, id: &str, who: &str, mode: PlayMode) -> Result<(), EngineError> {
        let media = vec![uri("track", 'b').parse().unwrap()];
        let action = Action::Play {
            media: media.try_into().unwrap(),
            profile: Some(profile(who)),
            mode,
        };
        self.execute(id, action).await
    }

    /// Changes a room's volume as with the buttons on the speaker.
    fn turn(&self, room: &str, volume: u8) {
        self.world
            .lock()
            .unwrap()
            .rooms
            .get_mut(room)
            .unwrap()
            .volume = volume;
    }

    async fn phone(&self, present: bool) {
        self.world.lock().unwrap().on_phone = if present {
            vec!["kids".into(), "sam".into()]
        } else {
            Vec::new()
        };
        let _events = self.engine.subscribe();
        self.until(|state| state.outputs().contains_key(&output(PHONE)) == present)
            .await;
    }

    fn login_file(&self, who: &str) -> std::path::PathBuf {
        self.directory.path().join(format!("logins/{who}.json"))
    }

    fn log(&self) -> Vec<String> {
        std::mem::take(&mut self.world.lock().unwrap().log)
    }
}

fn uri(kind: &str, letter: char) -> String {
    format!("spotify:{kind}:{}", letter.to_string().repeat(22))
}

#[tokio::test]
async fn setting_up_finds_out_whose_account_is_whose() {
    let home = Home::new().await;
    let engine = &home.engine;
    let sam = engine.add_person(" Sam ").unwrap();
    let kids = engine.add_person("Kids").unwrap();
    assert!(matches!(
        engine.begin_login(&sam, REDIRECT),
        Err(EngineError::NoClientId)
    ));
    engine.set_client_id(CLIENT.parse().unwrap()).unwrap();
    home.log_in(&sam, "sam").await.unwrap();
    let error = home.log_in(&kids, "sam").await.unwrap_err();
    assert!(matches!(error, EngineError::SameAccount(name) if name == "Sam"));
    assert!(!engine.state().profiles()[&kids].has_spotify);
    home.log_in(&kids, "kids").await.unwrap();

    let accounts = engine.sonos_accounts().await.unwrap();
    let suggestions: Vec<_> = accounts
        .iter()
        .map(|account| (account.serial, account.suggestion.clone()))
        .collect();
    assert_eq!(
        suggestions,
        [(3, Some(sam.clone())), (7, Some(kids.clone()))]
    );
    engine.link_sonos(&kids, 7).await.unwrap();
    assert!(engine.link_sonos(&kids, 99).await.is_err());
    let rooms = &home.world.lock().unwrap().rooms;
    assert!(rooms.values().all(|room| room.queue.is_empty()));
}

#[tokio::test]
async fn everything_is_remembered() {
    let Home {
        engine,
        config,
        directory,
        world: _world,
    } = Home::set_up().await;
    let before = engine.state().profiles().clone();
    let settings = engine.settings();
    drop(engine);
    let engine = Engine::start(config).unwrap();
    assert_eq!(engine.settings(), settings);
    assert_eq!(engine.state().profiles(), &before);
    assert!(before[&profile("kids")].has_spotify && before[&profile("kids")].has_sonos);

    engine.remove_person(&profile("kids")).unwrap();
    assert!(engine.settings().rooms.is_empty());
    assert!(!directory.path().join("logins/kids.json").exists());
    assert!(directory.path().join("logins/sam.json").exists());
}

#[tokio::test]
async fn each_room_plays_from_its_owners_account() {
    let home = Home::set_up().await;
    home.play(BEDROOM, &uri("playlist", 'p'), None)
        .await
        .unwrap();
    assert_eq!(
        home.log(),
        ["RINCON_BEDROOM volume 25", "RINCON_BEDROOM plays from 7"],
        "quiet before it starts"
    );
    home.play(OFFICE, &uri("track", 'a'), Some("sam"))
        .await
        .unwrap();
    assert_eq!(home.log(), ["RINCON_OFFICE plays from 3"]);
    home.until(|state| {
        let whose = |id| state.outputs()[&output(id)].playback.profile.clone();
        whose(BEDROOM) == Some(profile("kids")) && whose(OFFICE) == Some(profile("sam"))
    })
    .await;
}

#[tokio::test]
async fn nobodys_account_is_guessed() {
    let home = Home::set_up().await;
    let track = uri("track", 'a');
    let error = home.play(OFFICE, &track, None).await.unwrap_err();
    assert!(matches!(error, EngineError::NoProfile));
    let error = home.play(OFFICE, &track, Some("guest")).await.unwrap_err();
    assert!(matches!(error, EngineError::UnknownProfile(_)));
    let error = home.play("sonos:RINCON_ATTIC", &track, None).await;
    assert!(matches!(error, Err(EngineError::UnknownOutput(_))));
    assert!(home.log().is_empty());
    home.engine.remove_person(&profile("kids")).unwrap();
    home.play(OFFICE, &track, None).await.unwrap();
    assert_eq!(home.log(), ["RINCON_OFFICE plays from 3"], "the only one");
}

#[tokio::test]
async fn nobody_gets_past_a_volume_limit() {
    let home = Home::set_up().await;
    let volume = Volume::MAX;
    home.execute(BEDROOM, Action::SetVolume { volume })
        .await
        .unwrap();
    home.execute(OFFICE, Action::SetVolume { volume })
        .await
        .unwrap();
    assert_eq!(
        home.log(),
        ["RINCON_BEDROOM volume 25", "RINCON_OFFICE volume 100"]
    );
    home.play(OFFICE, &uri("track", 'a'), Some("kids"))
        .await
        .unwrap();
    assert_eq!(
        home.log(),
        ["RINCON_OFFICE volume 25", "RINCON_OFFICE plays from 7"]
    );
}

#[tokio::test]
async fn a_group_follows_its_leader() {
    let home = Home::set_up().await;
    home.execute(
        BEDROOM,
        Action::Join {
            leader: output(OFFICE),
        },
    )
    .await
    .unwrap();
    assert_eq!(
        home.log(),
        [
            "RINCON_BEDROOM volume 25",
            "RINCON_BEDROOM joins RINCON_OFFICE"
        ]
    );
    home.until(|state| state.outputs()[&output(BEDROOM)].follows == Some(output(OFFICE)))
        .await;
    home.execute(BEDROOM, Action::Pause).await.unwrap();
    home.execute(BEDROOM, Action::SetShuffle { shuffle: true })
        .await
        .unwrap();
    let minutes = 30.try_into().unwrap();
    home.execute(BEDROOM, Action::StartSleepTimer { minutes })
        .await
        .unwrap();
    assert_eq!(
        home.log(),
        [
            "RINCON_OFFICE Pause",
            "RINCON_OFFICE SetPlayMode",
            "RINCON_OFFICE ConfigureSleepTimer",
        ]
    );
    home.turn("RINCON_BEDROOM", 60);
    home.play(OFFICE, &uri("artist", 'r'), Some("sam"))
        .await
        .unwrap();
    assert_eq!(
        home.log(),
        ["RINCON_BEDROOM volume 25", "RINCON_OFFICE plays from 3"],
        "the kids' room stays quiet in every group"
    );
    home.execute(BEDROOM, Action::Leave).await.unwrap();
    assert_eq!(
        home.log(),
        ["RINCON_BEDROOM BecomeCoordinatorOfStandaloneGroup"]
    );
}

#[tokio::test]
async fn a_phone_plays_only_from_its_own_account() {
    let home = Home::set_up().await;
    home.turn("RINCON_BEDROOM", 25);
    let (_, _events) = home.engine.subscribe();
    home.until(|state| state.outputs().contains_key(&output(PHONE)))
        .await;
    let state = home.engine.state();
    let connect = |id: &&OutputId| matches!(id, OutputId::Connect(_));
    assert_eq!(
        state.outputs().keys().filter(connect).count(),
        1,
        "the office is reached directly"
    );
    home.play(PHONE, &uri("playlist", 'p'), None).await.unwrap();
    assert_eq!(home.log(), ["sam: /me/player/play?device_id=phone"]);
    let error = home.play(PHONE, &uri("track", 'a'), Some("kids")).await;
    assert!(matches!(error, Err(EngineError::Unsupported(_))));

    let media = vec![uri("playlist", 'p').parse().unwrap()];
    let action = Action::Play {
        media: media.try_into().unwrap(),
        profile: None,
        mode: PlayMode::Last,
    };
    home.execute(PHONE, action).await.unwrap();
    assert_eq!(home.log().len(), 2, "one request per track");
    home.engine
        .set_volume_cap(&profile("sam"), Some(Volume::new(30)))
        .await
        .unwrap();
    home.play(PHONE, &uri("album", 'l'), None).await.unwrap();
    assert_eq!(
        home.log(),
        [
            "sam: /me/player/volume?device_id=phone&volume_percent=30",
            "sam: /me/player/play?device_id=phone"
        ]
    );
    let error = home.execute(PHONE, Action::Leave).await.unwrap_err();
    assert!(matches!(error, EngineError::Unsupported(_)));
}

#[tokio::test]
async fn an_ended_login_is_noticed() {
    let home = Home::set_up().await;
    let (snapshot, mut events) = home.engine.subscribe();
    assert!(matches!(snapshot, Event::Snapshot { .. }));
    home.world.lock().unwrap().ended.push("kids".into());
    let artist = uri("artist", 'r');
    assert!(home.play(BEDROOM, &artist, None).await.is_err());
    let told = async {
        loop {
            if let Event::ProfilesChanged { profiles } = events.recv().await.unwrap() {
                return profiles;
            }
        }
    };
    let profiles = tokio::time::timeout(Duration::from_secs(5), told).await;
    let kids = profiles
        .unwrap()
        .into_iter()
        .find(|one| one.id == profile("kids"));
    assert!(!kids.unwrap().has_spotify);
    assert!(!home.login_file("kids").exists());

    home.log();
    home.play(BEDROOM, &uri("album", 'l'), None).await.unwrap();
    assert!(
        home.log().contains(&"RINCON_BEDROOM plays from 7".into()),
        "Sonos has its own login"
    );
    home.until(|state| state.outputs()[&output(BEDROOM)].playback.status == Status::Playing)
        .await;
}

#[tokio::test]
async fn a_limit_holds_whatever_makes_the_sound() {
    let home = Home::set_up().await;
    home.turn("RINCON_OFFICE", 100);
    home.play(BEDROOM, &uri("track", 'a'), None).await.unwrap();
    home.log();
    let leader = output(BEDROOM);
    home.execute(OFFICE, Action::Join { leader }).await.unwrap();
    let volume = Volume::MAX;
    home.execute(OFFICE, Action::SetVolume { volume })
        .await
        .unwrap();
    assert_eq!(
        home.log(),
        [
            "RINCON_OFFICE volume 25",
            "RINCON_OFFICE joins RINCON_BEDROOM",
            "RINCON_OFFICE volume 25",
        ]
    );
    for (action, name) in [
        (Action::Resume, "plays from 7"),
        (Action::Next, "Next"),
        (Action::Previous, "Previous"),
        (Action::SetMuted { muted: false }, "SetMute"),
    ] {
        home.turn("RINCON_BEDROOM", 90);
        home.execute(BEDROOM, action).await.unwrap();
        let quiet_first = [
            "RINCON_BEDROOM volume 25",
            &format!("RINCON_BEDROOM {name}"),
        ];
        assert_eq!(home.log(), quiet_first);
    }
}

#[tokio::test]
async fn a_limit_holds_for_music_that_waits() {
    let home = Home::set_up().await;
    home.play(OFFICE, &uri("track", 'a'), Some("sam"))
        .await
        .unwrap();
    home.turn("RINCON_OFFICE", 100);
    home.log();
    home.queue(OFFICE, "kids", PlayMode::Last).await.unwrap();
    let volume = Volume::MAX;
    home.execute(OFFICE, Action::SetVolume { volume })
        .await
        .unwrap();
    assert_eq!(
        home.log(),
        ["RINCON_OFFICE volume 25", "RINCON_OFFICE volume 25"]
    );
    home.play(OFFICE, &uri("track", 'a'), Some("sam"))
        .await
        .unwrap();
    home.execute(OFFICE, Action::SetVolume { volume })
        .await
        .unwrap();
    assert_eq!(
        home.log(),
        ["RINCON_OFFICE plays from 3", "RINCON_OFFICE volume 100"],
        "the kids' music is gone"
    );
}

#[tokio::test]
async fn a_limit_holds_for_commands_that_follow_at_once() {
    let home = Home::set_up().await;
    let volume = Volume::MAX;
    for _ in 0..5 {
        home.play(OFFICE, &uri("track", 'a'), Some("sam"))
            .await
            .unwrap();
        let play = uri("track", 'a');
        let (played, turned) = tokio::join!(
            home.play(OFFICE, &play, Some("kids")),
            home.execute(OFFICE, Action::SetVolume { volume }),
        );
        played.unwrap();
        turned.unwrap();
        let room = home.world.lock().unwrap().rooms["RINCON_OFFICE"].volume;
        assert_eq!(room, 25, "{:?}", home.log());
    }
}

#[tokio::test]
async fn a_shared_phone_belongs_to_its_owner() {
    let home = Home::set_up().await;
    home.turn("RINCON_BEDROOM", 25);
    let engine = &home.engine;
    home.phone(true).await;
    let playlist = uri("playlist", 'p');
    let error = home.play(PHONE, &playlist, None).await.unwrap_err();
    assert!(matches!(error, EngineError::NoProfile));
    let (sam, kids) = (profile("sam"), profile("kids"));
    engine
        .set_room_owner(&output(PHONE), Some(&sam))
        .await
        .unwrap();
    home.play(PHONE, &playlist, None).await.unwrap();
    assert_eq!(home.log(), ["sam: /me/player/play?device_id=phone"]);

    engine
        .set_room_owner(&output(PHONE), Some(&kids))
        .await
        .unwrap();
    home.phone(false).await;
    home.phone(true).await;
    let phone = engine.state().outputs()[&output(PHONE)].clone();
    assert_eq!(phone.default_profile, Some(kids), "also when it was away");
    home.play(PHONE, &playlist, Some("sam")).await.unwrap();
    let volume = Volume::MAX;
    home.execute(PHONE, Action::SetVolume { volume })
        .await
        .unwrap();
    assert_eq!(
        home.log(),
        [
            "sam: /me/player/volume?device_id=phone&volume_percent=25",
            "sam: /me/player/play?device_id=phone",
            "sam: /me/player/volume?device_id=phone&volume_percent=25",
        ],
        "the owner's limit holds for guests"
    );
}

#[tokio::test]
async fn a_phone_that_cannot_be_turned_down_stays_silent() {
    let home = Home::set_up().await;
    home.phone(true).await;
    home.world.lock().unwrap().phone_is_stubborn = true;
    let error = home.play(PHONE, &uri("playlist", 'p'), Some("kids")).await;
    assert!(matches!(error, Err(EngineError::TooLoud(name)) if name == "Phone"));
    assert_eq!(
        home.log(),
        [
            "kids: /me/player/play?device_id=phone",
            "kids: /me/player/pause?device_id=phone"
        ]
    );
}

#[tokio::test]
async fn what_the_phone_plays_elsewhere_is_noticed() {
    let home = Home::set_up().await;
    home.phone(true).await;
    home.play(PHONE, &uri("playlist", 'p'), Some("kids"))
        .await
        .unwrap();
    {
        let mut world = home.world.lock().unwrap();
        world.on_phone = vec!["sam".into()];
        world.phone_plays = true;
    }
    // Until then Spotify may still tell what was before.
    tokio::time::sleep(Duration::from_millis(3100)).await;
    let _events = home.engine.subscribe();
    let sam = Some(profile("sam"));
    home.until(|state| {
        let phone = state.outputs().get(&output(PHONE));
        phone.is_some_and(|phone| phone.playback.profile == sam)
    })
    .await;
    home.log();
    let volume = Volume::MAX;
    home.execute(PHONE, Action::SetVolume { volume })
        .await
        .unwrap();
    assert_eq!(
        home.log(),
        ["sam: /me/player/volume?device_id=phone&volume_percent=100"]
    );
}

#[tokio::test]
async fn one_failing_account_does_not_hide_the_others() {
    let home = Home::set_up().await;
    home.world.lock().unwrap().forbidden.push("kids".into());
    let _events = home.engine.subscribe();
    home.until(|state| state.outputs().contains_key(&output(PHONE)))
        .await;
}

#[tokio::test]
async fn an_old_failure_does_not_end_a_new_login() {
    let home = Home::set_up().await;
    home.world.lock().unwrap().ended.push("kids".into());
    let artist = uri("artist", 'r');
    let again = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        home.log_in(&profile("kids"), "kids2").await.unwrap();
    };
    let (old, ()) = tokio::join!(home.play(BEDROOM, &artist, None), again);
    assert!(old.is_err());
    assert!(home.login_file("kids").exists());
    assert!(home.engine.state().profiles()[&profile("kids")].has_spotify);
}

#[tokio::test]
async fn a_login_can_be_called_off() {
    let home = Home::set_up().await;
    let (engine, kids) = (&home.engine, profile("kids"));
    let state = |url: url::Url| url.query().unwrap().to_owned();
    let query = state(engine.begin_login(&kids, REDIRECT).unwrap());
    engine.remove_person(&kids).unwrap();
    assert_eq!(engine.add_person("Kids").unwrap(), kids);
    let late = engine.finish_login(&format!("code=old&{query}")).await;
    assert!(late.is_err(), "somebody else has this ID now");

    let calls_off: [&dyn Fn(); 3] = [
        &|| engine.log_out(&kids).unwrap(),
        &|| engine.remove_person(&kids).unwrap(),
        &|| {
            let other = "f".repeat(32).parse().unwrap();
            engine.set_client_id(other).unwrap();
        },
    ];
    for call_off in calls_off {
        if engine.settings().person(&kids).is_none() {
            engine.add_person("Kids").unwrap();
        }
        let login = home.log_in(&kids, "slow");
        let (result, ()) = tokio::join!(login, async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            call_off();
        });
        assert!(result.is_err());
        assert!(!home.login_file("kids").exists());
        let state = engine.state();
        assert!(
            state
                .profiles()
                .get(&kids)
                .is_none_or(|one| !one.has_spotify)
        );
    }
    assert!(!home.login_file("sam").exists(), "logins belong to one app");
}

#[tokio::test]
async fn an_account_in_sonos_has_one_owner() {
    let home = Home::set_up().await;
    let error = home
        .engine
        .link_sonos(&profile("sam"), 7)
        .await
        .unwrap_err();
    assert!(matches!(error, EngineError::SameAccount(name) if name == "Kids"));
}

#[tokio::test]
async fn a_rooms_queue_can_be_read_and_changed() {
    let home = Home::set_up().await;
    home.play(BEDROOM, &uri("track", 'a'), None).await.unwrap();
    home.queue(BEDROOM, "kids", PlayMode::Last).await.unwrap();
    let queue = home.engine.queue(&output(BEDROOM)).await.unwrap();
    assert_eq!((queue.items.len(), queue.current), (2, Some(1)));
    home.turn("RINCON_BEDROOM", 90);
    home.log();
    let (position, version) = (2.try_into().unwrap(), queue.version);
    home.execute(BEDROOM, Action::PlayFromQueue { position, version })
        .await
        .unwrap();
    assert_eq!(
        home.log(),
        ["RINCON_BEDROOM volume 25", "RINCON_BEDROOM plays from 7"]
    );
    home.execute(BEDROOM, Action::RemoveFromQueue { position, version })
        .await
        .unwrap();
    let again = home
        .execute(BEDROOM, Action::RemoveFromQueue { position, version })
        .await;
    assert!(again.is_err(), "the queue is another one now");
    let queue = home.engine.queue(&output(BEDROOM)).await.unwrap();
    assert_eq!(queue.items.len(), 1);
    home.execute(BEDROOM, Action::ClearQueue).await.unwrap();
    assert_eq!(home.log(), ["RINCON_BEDROOM RemoveAllTracksFromQueue"]);
}

#[tokio::test]
async fn pictures_come_only_from_speakers_and_spotify() {
    let home = Home::new().await;
    let office = home.world.lock().unwrap().addresses["RINCON_OFFICE"];
    for url in ["/getaa?s=1", &format!("http://{office}/getaa?s=1")] {
        assert_eq!(home.engine.art(url).await.unwrap(), b"a cover", "{url}");
    }
    let elsewhere = Router::new().fallback(|| async { "secret" });
    let elsewhere = serve(elsewhere).await;
    for url in [
        &format!("http://{elsewhere}/getaa?s=1"),
        &format!("http://{office}/status"),
        "https://example.com/scdn.co",
        "https://i.scdn.co.example.com/a",
        "https://i.scdn.co:8443/a",
        "http://i.scdn.co/a",
        "file:///etc/passwd",
        "/status/getaa?",
    ] {
        let error = home.engine.art(url).await.unwrap_err();
        assert!(matches!(error, EngineError::Unsupported(_)), "{url}");
    }
}

#[tokio::test]
async fn questions_go_to_the_right_library() {
    let home = Home::set_up().await;
    for (who, title) in [("sam", "Sam's Mix"), ("kids", "Lullabies")] {
        let query = serde_json::from_str(r#"{"ask":"playlists"}"#).unwrap();
        let answer = home.engine.ask(&profile(who), &query).await.unwrap();
        let Answer::Entries(page) = answer else {
            panic!("{answer:?}")
        };
        assert_eq!(page.items[0].title, title);
    }
    let kids = profile("kids");
    home.engine.log_out(&kids).unwrap();
    let error = home.engine.ask(&kids, &Query::TopTracks).await;
    assert!(matches!(error, Err(EngineError::NotLoggedIn(name)) if name == "Kids"));
}

#[tokio::test]
async fn limits_survive_a_restart() {
    let mut home = Home::set_up().await;
    home.play(OFFICE, &uri("track", 'a'), Some("sam"))
        .await
        .unwrap();
    home.queue(OFFICE, "kids", PlayMode::Last).await.unwrap();
    home.engine = Engine::start(home.config.clone()).unwrap();
    home.until(|state| state.outputs().len() == 2).await;
    home.turn("RINCON_OFFICE", 100);
    home.log();
    let volume = Volume::MAX;
    home.execute(OFFICE, Action::SetVolume { volume })
        .await
        .unwrap();
    home.turn("RINCON_OFFICE", 100);
    home.execute(OFFICE, Action::Next).await.unwrap();
    assert_eq!(
        home.log(),
        [
            "RINCON_OFFICE volume 25",
            "RINCON_OFFICE volume 25",
            "RINCON_OFFICE Next"
        ]
    );
}

#[tokio::test]
async fn a_limit_ends_with_the_music() {
    let home = Home::set_up().await;
    let volume = Volume::MAX;
    let loud = async || {
        home.log();
        home.execute(OFFICE, Action::SetVolume { volume })
            .await
            .unwrap();
        home.log()
    };
    home.turn("RINCON_OFFICE", 90);
    let episode = home.play(OFFICE, &uri("episode", 'e'), Some("kids")).await;
    assert!(episode.is_err());
    assert_eq!(home.log(), [""; 0], "nothing was going to play");
    assert_eq!(loud().await, ["RINCON_OFFICE volume 100"]);
    home.play(OFFICE, &uri("track", 'a'), Some("kids"))
        .await
        .unwrap();
    assert_eq!(loud().await, ["RINCON_OFFICE volume 25"]);
    if let Some(room) = home.world.lock().unwrap().rooms.get_mut("RINCON_OFFICE") {
        room.source = "x-rincon-mp3radio://news".into();
    }
    assert_eq!(loud().await, ["RINCON_OFFICE volume 100"]);
    let version = home.engine.queue(&output(OFFICE)).await.unwrap().version;
    let position = 1.try_into().unwrap();
    home.execute(OFFICE, Action::PlayFromQueue { position, version })
        .await
        .unwrap();
    assert_eq!(
        home.log(),
        ["RINCON_OFFICE volume 25", "RINCON_OFFICE plays from 7"],
        "the kids' music was still waiting"
    );
}

#[tokio::test]
async fn a_slow_room_holds_up_only_itself() {
    let home = Home::set_up().await;
    if let Some(room) = home.world.lock().unwrap().rooms.get_mut("RINCON_BEDROOM") {
        room.slow = Some(("GetVolume", Duration::from_secs(1)));
    }
    let volume = Volume::MAX;
    let office = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        let start = Instant::now();
        home.execute(OFFICE, Action::SetVolume { volume })
            .await
            .unwrap();
        start.elapsed()
    };
    let (bedroom, office) = tokio::join!(home.execute(BEDROOM, Action::Resume), office);
    bedroom.unwrap();
    assert!(office < Duration::from_millis(500), "{office:?}");
}

#[tokio::test]
async fn rooms_can_join_each_other_at_the_same_time() {
    let home = Home::set_up().await;
    let join = |room, leader| {
        let leader = output(leader);
        home.execute(room, Action::Join { leader })
    };
    let both = async { tokio::join!(join(OFFICE, BEDROOM), join(BEDROOM, OFFICE)) };
    let done = tokio::time::timeout(Duration::from_secs(5), both).await;
    let (one, other) = done.expect("they waited for each other");
    assert!(one.is_ok() || other.is_ok());
}

#[tokio::test]
async fn a_paused_guest_does_not_lift_the_limit() {
    let home = Home::set_up().await;
    home.phone(true).await;
    {
        let mut world = home.world.lock().unwrap();
        world.phone_plays = true;
        world.phone_is_paused = true;
    }
    home.play(PHONE, &uri("playlist", 'p'), Some("kids"))
        .await
        .unwrap();
    // Until then nothing Spotify tells counts.
    tokio::time::sleep(Duration::from_millis(3100)).await;
    let _events = home.engine.subscribe();
    home.until(|state| state.outputs()[&output(PHONE)].playback.status == Status::Paused)
        .await;
    home.log();
    let volume = Volume::MAX;
    home.execute(PHONE, Action::SetVolume { volume })
        .await
        .unwrap();
    assert_eq!(
        home.log(),
        ["kids: /me/player/volume?device_id=phone&volume_percent=25"]
    );
}

#[tokio::test]
async fn a_phone_can_still_be_used_after_the_last_player_is_gone() {
    let home = Home::set_up().await;
    home.phone(true).await;
    home.play(PHONE, &uri("playlist", 'p'), Some("kids"))
        .await
        .unwrap();
    home.world.lock().unwrap().phone_volume = 80;
    home.log();
    home.play(PHONE, &uri("playlist", 'p'), Some("sam"))
        .await
        .unwrap();
    assert_eq!(
        home.log(),
        ["sam: /me/player/play?device_id=phone"],
        "the kids' limit went with their music"
    );
    home.play(PHONE, &uri("playlist", 'p'), Some("kids"))
        .await
        .unwrap();
    home.engine.log_out(&profile("kids")).unwrap();
    let _events = home.engine.subscribe();
    tokio::time::sleep(Duration::from_millis(600)).await;
    home.log();
    home.execute(PHONE, Action::Pause).await.unwrap();
    assert_eq!(home.log(), ["sam: /me/player/pause?device_id=phone"]);
}

#[tokio::test]
async fn a_command_is_finished_even_when_nobody_waits() {
    let home = Home::set_up().await;
    home.phone(true).await;
    home.world.lock().unwrap().phone_is_stubborn = true;
    let playlist = uri("playlist", 'p');
    let play = home.play(PHONE, &playlist, Some("kids"));
    let gave_up = tokio::time::timeout(Duration::from_millis(200), play).await;
    assert!(gave_up.is_err());
    tokio::time::sleep(Duration::from_millis(600)).await;
    let log = home.log();
    assert!(log.last().unwrap().contains("pause"), "{log:?}");
}

#[tokio::test]
async fn a_limit_is_checked_and_applied_in_one_go() {
    let home = Home::set_up().await;
    if let Some(room) = home.world.lock().unwrap().rooms.get_mut("RINCON_OFFICE") {
        room.slow = Some(("SetVolume", Duration::from_millis(150)));
    }
    let volume = Volume::MAX;
    let track = uri("track", 'a');
    let play = async {
        tokio::time::sleep(Duration::from_millis(75)).await;
        home.play(OFFICE, &track, Some("kids")).await
    };
    let louder = home.execute(OFFICE, Action::SetVolume { volume });
    let (louder, play) = tokio::join!(louder, play);
    louder.and(play).unwrap();
    assert_eq!(home.world.lock().unwrap().rooms["RINCON_OFFICE"].volume, 25);
}

#[tokio::test]
async fn a_new_limit_holds_at_once() {
    let home = Home::set_up().await;
    let kids = profile("kids");
    let engine = &home.engine;
    let quiet = |cap| engine.set_volume_cap(&kids, Some(Volume::new(cap)));
    quiet(20).await.unwrap();
    assert_eq!(home.log(), ["RINCON_BEDROOM volume 20"]);
    quiet(90).await.unwrap();
    assert!(home.log().is_empty(), "nothing gets louder on its own");
    quiet(15).await.unwrap();
    let office = output(OFFICE);
    engine.set_room_owner(&office, Some(&kids)).await.unwrap();
    assert_eq!(
        home.log(),
        ["RINCON_BEDROOM volume 15", "RINCON_OFFICE volume 15"]
    );
}

#[tokio::test]
async fn a_new_limit_reaches_a_phone() {
    let home = Home::set_up().await;
    home.phone(true).await;
    home.play(PHONE, &uri("track", 'a'), Some("sam"))
        .await
        .unwrap();
    home.log();
    let limit = Some(Volume::new(35));
    let sam = profile("sam");
    home.engine.set_volume_cap(&sam, limit).await.unwrap();
    assert_eq!(home.world.lock().unwrap().phone_volume, 35);
}

#[tokio::test]
async fn nobody_turns_it_up_while_a_queue_starts() {
    let home = Home::set_up().await;
    home.queue(OFFICE, "kids", PlayMode::Last).await.unwrap();
    let version = {
        let mut world = home.world.lock().unwrap();
        let room = world.rooms.get_mut("RINCON_OFFICE").unwrap();
        "x-rincon-mp3radio://station".clone_into(&mut room.source);
        room.slow = Some(("SetAVTransportURI", Duration::from_millis(150)));
        u32::try_from(room.version).unwrap()
    };
    let position = NonZeroU32::MIN;
    let start = home.execute(OFFICE, Action::PlayFromQueue { position, version });
    let louder = async {
        tokio::time::sleep(Duration::from_millis(75)).await;
        let volume = Volume::MAX;
        home.execute(OFFICE, Action::SetVolume { volume }).await
    };
    let (start, louder) = tokio::join!(start, louder);
    start.and(louder).unwrap();
    let volume = home.world.lock().unwrap().rooms["RINCON_OFFICE"].volume;
    assert_eq!(volume, 25, "{:?}", home.log());
}
