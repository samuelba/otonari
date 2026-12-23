//! An agent in the engine's fake household.

#[path = "../../../otonari-soloist/tests/fake/mod.rs"]
mod fake;
#[path = "../../../otonari-engine/tests/household/world.rs"]
#[allow(dead_code, unused_imports)]
mod world;

use rmcp::ServiceExt as _;
use rmcp::model::{CallToolRequestParams, Tool};
use rmcp::service::{RoleClient, RunningService};
use serde_json::{Value, json};
use tokio::net::UnixListener;

use crate::world::{Duration, Home, uri};

struct Agent {
    home: Home,
    client: RunningService<RoleClient, ()>,
    door: tokio::task::JoinHandle<()>,
}

impl Agent {
    async fn at(home: Home) -> Self {
        let path = home.directory.path().join("agent.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let door = tokio::spawn(otonari_mcp::serve_socket(home.engine.clone(), listener));
        // As `otonari mcp` does it.
        let (agent, program) = tokio::io::duplex(64 * 1024);
        tokio::spawn(async move {
            let (input, output) = tokio::io::split(program);
            otonari_mcp::relay(&path, input, output).await
        });
        let client = ().serve(agent).await.unwrap();
        Self { home, client, door }
    }

    async fn new() -> Self {
        Self::at(Home::set_up().await).await
    }

    async fn tools(&self) -> Vec<Tool> {
        self.client.list_all_tools().await.unwrap()
    }

    /// The answer, or what went wrong.
    async fn call(&self, tool: &'static str, arguments: Value) -> Result<Value, String> {
        let Value::Object(arguments) = arguments else {
            panic!("arguments are an object")
        };
        let call = CallToolRequestParams::new(tool).with_arguments(arguments);
        let answer = self.client.call_tool(call).await;
        let answer = answer.map_err(|error| error.to_string())?;
        let text = answer.content.first().and_then(|part| part.as_text());
        let text = text.map(|text| text.text.clone()).unwrap_or_default();
        if answer.is_error == Some(true) {
            return Err(text);
        }
        Ok(answer.structured_content.unwrap_or(Value::String(text)))
    }
}

#[tokio::test]
async fn an_agent_learns_what_there_is() {
    let agent = Agent::new().await;
    let info = agent.client.peer_info().unwrap();
    assert!(info.instructions.as_ref().unwrap().contains("wrong one"));
    let info = serde_json::to_value(info.as_ref()).unwrap().to_string();
    assert!(info.contains(r#""name":"otonari""#) && info.contains(env!("CARGO_PKG_VERSION")));
    let rooms = agent.call("list_rooms", json!({})).await.unwrap();
    let names = rooms["rooms"].as_array().unwrap().iter();
    let names: Vec<_> = names.map(|room| room["name"].as_str().unwrap()).collect();
    assert!(
        names.contains(&"OFFICE") && names.contains(&"BEDROOM"),
        "{names:?}"
    );
    assert!(
        names.contains(&"Phone"),
        "Connect devices are looked for: {names:?}"
    );
    let people = agent.call("list_people", json!({})).await.unwrap();
    assert_eq!(
        people["people"],
        json!([
            {"name": "Kids", "logged_in": true, "plays_on_sonos": true, "volume_limit": 25},
            {"name": "Sam", "logged_in": true, "plays_on_sonos": true},
        ])
    );
}

#[tokio::test]
async fn every_tool_explains_itself() {
    let agent = Agent::new().await;
    let tools = agent.tools().await;
    assert_eq!(tools.len(), 12);
    for tool in tools {
        assert!(
            tool.description.is_some_and(|text| text.len() > 20),
            "{}",
            tool.name
        );
        let hints = tool.annotations.unwrap();
        assert!(hints.title.is_some(), "{}", tool.name);
        let is_question = ["list_", "get_", "look_", "search"];
        let is_question = is_question.iter().any(|start| tool.name.starts_with(start));
        assert_eq!(
            hints.read_only_hint == Some(true),
            is_question,
            "{}",
            tool.name
        );
    }
}

#[tokio::test]
async fn good_night_music_comes_from_the_kids_account() {
    let agent = Agent::new().await;
    let playlists = json!({"what": "playlists", "person": "kids"});
    let found = agent.call("get_library", playlists).await.unwrap();
    assert_eq!(found["playlists"][0]["title"], "Lullabies");
    let play = json!({"room": "bedroom", "uris": [found["playlists"][0]["uri"]]});
    let room = agent.call("play", play).await.unwrap();
    assert_eq!(room["belongs_to"], "Kids");
    assert_eq!(room["volume"], 25);
    let log = agent.home.log();
    assert_eq!(
        log,
        ["RINCON_BEDROOM volume 25", "RINCON_BEDROOM plays from 7"]
    );
}

#[tokio::test]
async fn an_agent_gets_past_no_limit() {
    let agent = Agent::new().await;
    let loud = json!({"room": "Bedroom", "volume": 100});
    let room = agent.call("set_volume", loud.clone()).await.unwrap();
    assert_eq!(room["volume"], 25);
    // Not by playing from another account either.
    let play = json!({"room": "Bedroom", "uris": [uri("track", 'a')], "person": "Sam"});
    agent.call("play", play).await.unwrap();
    let room = agent.call("set_volume", loud).await.unwrap();
    assert_eq!(room["volume"], 25);
    let error = agent.call("set_volume", json!({"room": "Bedroom", "volume": 101}));
    assert_eq!(error.await.unwrap_err(), "A volume is between 0 and 100");
}

#[tokio::test]
async fn what_is_unclear_is_asked_and_not_guessed() {
    let agent = Agent::new().await;
    let song = uri("track", 'a');
    for (tool, arguments, expected) in [
        (
            "play",
            json!({"room": "Garage", "uris": [song]}),
            "There is no room",
        ),
        (
            "play",
            json!({"room": "Office", "uris": [song]}),
            "play from: Kids, Sam",
        ),
        (
            "play",
            json!({"room": "room", "uris": [song]}),
            "The rooms are: BEDROOM",
        ),
        (
            "get_queue",
            json!({"room": "Phone"}),
            "does not tell the queue of Phone",
        ),
        (
            "group_rooms",
            json!({"leader": "Office", "rooms": ["Bedroom", "Phone"]}),
            "Only Sonos rooms can be grouped, not Phone",
        ),
        (
            "play",
            json!({"room": "Office", "uris": [song], "person": "Robin"}),
            "nobody called",
        ),
        (
            "play",
            json!({"room": "Office", "uris": ["the song"]}),
            "Not a Spotify URI",
        ),
        (
            "play",
            json!({"room": "Office", "uris": []}),
            "between 1 and",
        ),
        (
            "play",
            json!({"room": "Office", "uris": vec![song.clone(); 201]}),
            "at most 200",
        ),
        (
            "play",
            json!({"room": "Office", "uris": [song], "persn": "Kids"}),
            "persn",
        ),
        (
            "get_library",
            json!({"what": "liked_songs"}),
            "Say whose library: Kids, Sam",
        ),
        ("search", json!({"text": " "}), "Say what"),
        ("look_inside", json!({"uri": song}), "Only albums"),
    ] {
        let error = agent.call(tool, arguments.clone()).await.unwrap_err();
        assert!(error.contains(expected), "{arguments}: {error}");
    }
    assert!(agent.home.log().is_empty());
}

#[tokio::test]
async fn an_agent_finds_music() {
    let agent = Agent::new().await;
    let found = agent.call("search", json!({"text": "calm"})).await.unwrap();
    let song = json!({"title": "Track", "artist": "", "uri": uri("track", 'a'), "seconds": 1});
    assert_eq!(found["songs"], json!([song]));
    assert_eq!(found["artists"][0]["title"], "Artist");
    assert!(found["next"].is_null(), "there is no second page");
    assert!(!found.to_string().contains("art_url"));
    let artist = json!({"uri": found["artists"][0]["uri"]});
    let albums = agent.call("look_inside", artist).await.unwrap();
    assert_eq!(albums["albums"][0]["title"], "Album");
    let inside = json!({"uri": uri("playlist", 'p')});
    let songs = agent.call("look_inside", inside).await.unwrap();
    assert_eq!(songs["songs"].as_array().unwrap().len(), 2);
    let liked = json!({"what": "liked_songs", "person": "Sam"});
    let liked = agent.call("get_library", liked).await.unwrap();
    assert_eq!(liked["next"], 1, "{liked}");
    let recent = json!({"what": "recent", "person": "Sam"});
    let recent = agent.call("get_library", recent).await.unwrap();
    assert_eq!(recent["songs"][0]["uri"], uri("track", 'r'));
}

#[tokio::test]
async fn an_agent_handles_the_rooms() {
    let agent = Agent::new().await;
    let play = json!({"room": "Office", "uris": [uri("track", 'a')], "person": "Sam"});
    let room = agent.call("play", play).await.unwrap();
    assert_eq!(
        (&room["status"], &room["plays_from"]),
        (&json!("playing"), &json!("Sam"))
    );
    let later =
        json!({"room": "Office", "uris": [uri("track", 'b')], "person": "Sam", "when": "last"});
    agent.call("play", later).await.unwrap();
    let queue = agent
        .call("get_queue", json!({"room": "Office"}))
        .await
        .unwrap();
    assert_eq!(queue["songs"].as_array().unwrap().len(), 2, "{queue}");
    let pause = json!({"room": "Office", "action": "pause"});
    let room = agent.call("control", pause).await.unwrap();
    assert_ne!(room["status"], "playing");
    let together = json!({"leader": "Office", "rooms": ["Bedroom", "Office"]});
    let room = agent.call("group_rooms", together).await.unwrap();
    assert_eq!(room["together_with"], json!(["BEDROOM"]));
    let room = agent
        .call("ungroup_room", json!({"room": "Bedroom"}))
        .await
        .unwrap();
    assert!(room["together_with"].is_null());
    let sleep = json!({"room": "Bedroom", "minutes": 30});
    let said = agent.call("sleep_timer", sleep).await.unwrap();
    assert_eq!(said, "BEDROOM pauses in 30 minutes");
    let awake = json!({"room": "Bedroom", "minutes": 0});
    let said = agent.call("sleep_timer", awake).await.unwrap();
    assert_eq!(said, "BEDROOM has no sleep timer");
}

#[tokio::test]
async fn closing_the_door_ends_the_conversation() {
    let agent = Agent::new().await;
    agent.call("list_people", json!({})).await.unwrap();
    agent.door.abort();
    let asked = agent.call("list_people", json!({}));
    let asked = tokio::time::timeout(Duration::from_secs(5), asked).await;
    assert!(asked.expect("it waits forever").is_err());
}

fn slow_devices(home: &Home, delay: Duration) {
    home.world.lock().unwrap().slow_spotify = Some(("/me/player", delay));
}

#[tokio::test]
async fn questions_at_the_same_time_all_find_the_devices() {
    let home = Home::set_up().await;
    slow_devices(&home, Duration::from_millis(100));
    let agent = Agent::at(home).await;
    let ask = || agent.call("list_rooms", json!({}));
    let (one, two) = tokio::join!(ask(), ask());
    for rooms in [one, two] {
        assert!(rooms.unwrap().to_string().contains("Phone"));
    }
}

#[tokio::test]
async fn a_slow_device_is_waited_for() {
    let agent = Agent::new().await;
    let play = json!({"room": "Phone", "uris": [uri("track", 'a')], "person": "Sam"});
    agent.call("play", play).await.unwrap();
    slow_devices(&agent.home, Duration::from_millis(400));
    let quiet = json!({"room": "Phone", "volume": 15});
    let room = agent.call("set_volume", quiet).await.unwrap();
    assert_eq!(room["volume"], 15, "{room}");
    assert!(room["may_be_outdated"].is_null());
    slow_devices(&agent.home, Duration::from_secs(6));
    let loud = json!({"room": "Phone", "volume": 30});
    let room = agent.call("set_volume", loud).await.unwrap();
    assert_eq!(room["may_be_outdated"], true, "{room}");
}
