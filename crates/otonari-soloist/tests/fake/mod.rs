//! A Soloist that makes no sound: a script that is started and stopped, and a WebSocket that
//! answers where the script was told to listen.

// Not every test uses everything.
#![allow(dead_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use futures::{SinkExt as _, StreamExt as _};
use otonari_soloist::Config;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::broadcast;
use tokio::task::JoinHandle;
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message;

pub const DEVICE: &str = "5d0c5b5e-0000-4000-8000-000000000001";
const RUNS: &str = r#"#!/bin/sh
folder=$(dirname "$0")
trap 'echo bye > "$folder/stopped"; exit 0' TERM
echo $$ > "$folder/soloist.pid"
printf '%s\n' "$*" >> "$folder/started"
echo "2026-01-02 03:04:05.678: client expires in 89 days"
echo "2026-01-02 03:04:05.678: ready, device_name=Otonari device_id=DEVICE"
echo "2026-01-02 03:04:05.678: logged in as ACCOUNT"
while [ -e "$folder/soloist" ] && [ ! -e "$folder/crash" ]; do sleep 0.02; done
rm "$folder/crash"
exit 7
"#;

#[derive(Debug, Default)]
#[allow(clippy::struct_excessive_bools)]
pub struct World {
    pub logged_in: bool,
    pub active: bool,
    pub status: &'static str,
    pub volume: u64,
    pub uri: String,
    pub queue: Vec<String>,
    /// Commands in order, without the ones nobody has to know.
    pub log: Vec<String>,
    /// The command that is refused.
    pub refuses: Option<&'static str>,
    /// The command that gets no answer.
    pub ignores: Option<&'static str>,
    /// Goes to full volume when it plays for the first time, as Soloist does with `PipeWire`.
    pub jumps: bool,
    /// Drops the connection while the program still runs.
    pub hangs_up: bool,
}

impl World {
    fn state(&self) -> Value {
        json!({
            "type": "playback_state", "status": self.status, "is_active": self.active,
            "volume": self.volume, "item": item(&self.uri),
            "position": {"position_ms": 1000, "timestamp_ms": 0, "speed": 1.0},
            "options": {"shuffle": false, "repeat": "off"},
        })
    }
}

fn item(uri: &str) -> Value {
    json!({"uri": uri, "decorations": {
        "identity": {"name": format!("Title of {uri}")},
        "playback": {"duration_ms": 200_000},
    }})
}

pub struct Fake {
    pub folder: tempfile::TempDir,
    world: Arc<Mutex<World>>,
    events: broadcast::Sender<Value>,
    serving: JoinHandle<()>,
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.serving.abort();
    }
}

impl Fake {
    /// Logged in to the Spotify account `account`.
    pub fn new(account: &str) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let world = Arc::new(Mutex::new(World {
            logged_in: true,
            status: "paused",
            volume: 90,
            uri: "spotify:track:0000000000000000000009".into(),
            ..World::default()
        }));
        let events = broadcast::Sender::new(64);
        let started = folder.path().join("started");
        let serving = tokio::spawn(serve(started, world.clone(), events.clone()));
        let fake = Self {
            folder,
            world,
            events,
            serving,
        };
        fake.pair(account);
        fake
    }

    pub fn config(&self) -> Config {
        Config {
            program: Some(self.folder.path().join("soloist")),
            folder: self.folder.path().to_owned(),
            name: "Otonari".into(),
            pace: Duration::from_millis(20),
        }
    }

    pub fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap()
    }

    pub fn share(&self) -> Arc<Mutex<World>> {
        self.world.clone()
    }

    pub fn events(&self) -> broadcast::Sender<Value> {
        self.events.clone()
    }

    pub fn has(&self, file: &str) -> bool {
        self.folder.path().join(file).exists()
    }

    /// The next start is logged in to `account`, or does not tell when that is empty.
    pub fn pair(&self, account: &str) {
        let script = RUNS.replace("DEVICE", DEVICE).replace("ACCOUNT", account);
        write_program(&self.folder.path().join("soloist"), &script);
    }

    /// Somebody uses their Spotify app.
    pub fn elsewhere(&self, change: impl FnOnce(&mut World)) {
        tell(&self.world, &self.events, change);
    }
}

pub fn tell(
    world: &Mutex<World>,
    events: &broadcast::Sender<Value>,
    change: impl FnOnce(&mut World),
) {
    let mut world = world.lock().unwrap();
    change(&mut world);
    let auth = json!({
        "type": "auth_state", "logged_in": world.logged_in, "is_active": world.active,
    });
    let _ = events.send(auth);
    let _ = events.send(world.state());
}

pub fn write_program(path: &Path, script: &str) {
    // Renamed into place: a file that is open for writing cannot be run.
    let draft = path.with_extension("draft");
    fs::write(&draft, script).unwrap();
    fs::set_permissions(&draft, fs::Permissions::from_mode(0o755)).unwrap();
    fs::rename(draft, path).unwrap();
}

/// Listens wherever the script was told to, each time it starts.
async fn serve(started: PathBuf, world: Arc<Mutex<World>>, events: broadcast::Sender<Value>) {
    let mut seen = 0;
    let mut running: Option<JoinHandle<()>> = None;
    loop {
        let starts = fs::read_to_string(&started).unwrap_or_default();
        if let Some(line) = starts.lines().nth(seen) {
            seen += 1;
            let mut words = line.split(' ');
            let address = words.find(|word| word.starts_with("127.0.0.1:")).unwrap();
            let listener = bind(address).await;
            if let Some(before) = running.take() {
                before.abort();
            }
            running = Some(tokio::spawn(listen(
                listener,
                world.clone(),
                events.clone(),
            )));
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Another test may have taken the port since it was found to be free.
async fn bind(address: &str) -> TcpListener {
    for _ in 0..400 {
        if let Ok(listener) = TcpListener::bind(address).await {
            return listener;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("{address} stays in use");
}

/// Serves one client at a time.
pub async fn listen(
    listener: TcpListener,
    world: Arc<Mutex<World>>,
    events: broadcast::Sender<Value>,
) {
    while let Ok((stream, _)) = listener.accept().await {
        let Ok(mut socket) = accept_async(stream).await else {
            continue;
        };
        let mut news = events.subscribe();
        let hello = {
            let world = world.lock().unwrap();
            let auth = |logged_in| json!({"type": "auth_state", "logged_in": logged_in});
            let mut hello = vec![auth(false)];
            if world.logged_in {
                hello.extend([auth(true), world.state()]);
            }
            hello
        };
        for message in hello {
            socket
                .send(Message::text(message.to_string()))
                .await
                .unwrap();
        }
        loop {
            let answers = tokio::select! {
                () = tokio::time::sleep(Duration::from_millis(5)) => {
                    if std::mem::take(&mut world.lock().unwrap().hangs_up) {
                        return;
                    }
                    Vec::new()
                }
                Ok(event) = news.recv() => vec![event],
                frame = socket.next() => match frame {
                    Some(Ok(Message::Text(text))) => {
                        answer(&mut world.lock().unwrap(), &serde_json::from_str(&text).unwrap())
                    }
                    Some(Ok(_)) => Vec::new(),
                    _ => break,
                },
            };
            for message in answers {
                if socket
                    .send(Message::text(message.to_string()))
                    .await
                    .is_err()
                {
                    break;
                }
            }
        }
    }
}

fn answer(world: &mut World, command: &Value) -> Vec<Value> {
    assert_eq!(command["type"], "command");
    let name = command["command"].as_str().unwrap();
    let argument = ["uri", "volume", "position_ms", "enabled"]
        .iter()
        .find_map(|key| command.get(*key))
        .map(|value| format!(" {}", value.to_string().trim_matches('"')));
    world
        .log
        .push(format!("{name}{}", argument.unwrap_or_default()));
    if world.refuses == Some(name) {
        return vec![json!({"type": "error", "message": "not now"})];
    }
    if world.ignores == Some(name) {
        return Vec::new();
    }
    let mut answers = vec![json!({"type": "command_result", "command": name})];
    let play = |world: &mut World, answers: &mut Vec<Value>| {
        world.status = "playing";
        answers.push(world.state());
        if std::mem::take(&mut world.jumps) {
            world.volume = 100;
            answers.push(json!({"type": "volume_changed", "volume": 100}));
        }
    };
    match name {
        "play" => {
            if let Some(uri) = command["uri"].as_str() {
                uri.clone_into(&mut world.uri);
                world.queue.clear();
            }
            world.active = true;
            play(world, &mut answers);
        }
        "pause" => {
            world.status = "paused";
            answers.push(json!({"type": "playback_changed", "status": "paused"}));
        }
        "skip_next" if !world.queue.is_empty() => {
            world.uri = world.queue.remove(0);
            answers.push(json!({"type": "track_changed", "item": item(&world.uri)}));
        }
        // It may tell the new position only.
        "seek" => {
            let position = json!({"position_ms": command["position_ms"], "timestamp_ms": 0});
            answers = vec![json!({"type": "position_sync", "position": position})];
        }
        "set_volume" => {
            // In 16 steps.
            let volume = command["volume"].as_u64().unwrap();
            world.volume = (volume * 16 / 100) * 100 / 16;
            answers.push(json!({"type": "volume_changed", "volume": world.volume}));
        }
        "add_to_queue" => {
            world
                .queue
                .push(command["uri"].as_str().unwrap().to_owned());
            let upcoming = world.queue.iter();
            let upcoming =
                upcoming.map(|uri| json!({"uid": uri, "source": "queue", "item": item(uri)}));
            let upcoming: Vec<_> = upcoming.collect();
            answers.push(json!({"type": "queue_changed", "previous": [], "upcoming": upcoming}));
        }
        "activate" => {
            world.active = true;
            answers.push(json!({"type": "device_changed", "is_active": true}));
        }
        _ => {}
    }
    answers
}
