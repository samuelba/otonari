//! Keeps Soloist running and lets others control it.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use otonari_core::{LocalStage, MediaUri, Repeat, Volume};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep, timeout};

use crate::connection::Connection;
use crate::player::Player;
use crate::process::{self, Program};
use crate::wire::{Command, Message};
use crate::{SoloistError, View};

const PATIENCE: Duration = Duration::from_secs(5);
/// How long it may take until it listens.
const SLOWEST_START: Duration = Duration::from_secs(10);
const KNOCK: Duration = Duration::from_millis(20);
/// A run that lasted this long was a good one.
const GOOD_RUN: Duration = Duration::from_secs(60);

#[derive(Debug, Clone)]
pub struct Config {
    /// Searched for in the usual places when absent.
    pub program: Option<PathBuf>,
    /// Where Soloist keeps its key and its session.
    pub folder: PathBuf,
    /// What Spotify's apps call this computer.
    pub name: String,
    /// How long to wait at least before trying again.
    pub pace: Duration,
}

impl Config {
    /// `None` without a home folder.
    pub fn new(name: impl Into<String>) -> Option<Self> {
        Some(Self {
            program: None,
            folder: process::default_folder()?,
            name: name.into(),
            pace: Duration::from_secs(1),
        })
    }
}

type Answer = Result<(), SoloistError>;

#[derive(Debug)]
enum Request {
    Do(Command, oneshot::Sender<Answer>),
    SetVolume(Volume, oneshot::Sender<Answer>),
    SetMuted(bool, oneshot::Sender<Answer>),
    Cap(Volume, oneshot::Sender<Answer>),
}

impl Request {
    /// Nobody waits for it any more, so it must not happen later.
    fn is_given_up(&self) -> bool {
        let (Self::Do(_, answer)
        | Self::SetVolume(_, answer)
        | Self::SetMuted(_, answer)
        | Self::Cap(_, answer)) = self;
        answer.is_closed()
    }
}

/// Clones control the same Soloist. It ends with the last one.
#[derive(Debug, Clone)]
pub struct Soloist {
    requests: mpsc::UnboundedSender<Request>,
    view: watch::Receiver<View>,
    running: Arc<Running>,
}

#[derive(Debug)]
struct Running {
    closing: watch::Sender<bool>,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        let task = self.task.get_mut().unwrap_or_else(PoisonError::into_inner);
        if let Some(task) = task {
            task.abort();
        }
    }
}

impl Soloist {
    /// Keeps it running from now on, at `volume`. Needs a Tokio runtime.
    pub fn start(config: Config, volume: Volume) -> Self {
        let player = Player::new(volume);
        let (sender, view) = watch::channel(player.view());
        let (requests, receiver) = mpsc::unbounded_channel();
        let (closing, closed) = watch::channel(false);
        let service = Service {
            config,
            player,
            view: sender,
            requests: receiver,
            waiting: VecDeque::new(),
        };
        let task = tokio::spawn(service.run(closed));
        let running = Arc::new(Running {
            closing,
            task: Mutex::new(Some(task)),
        });
        Self {
            requests,
            view,
            running,
        }
    }

    /// Stops Soloist, unless it ran before.
    pub async fn close(&self) {
        self.running.closing.send_replace(true);
        let task = self.running.task.lock();
        let task = task.unwrap_or_else(PoisonError::into_inner).take();
        if let Some(task) = task {
            let _ = task.await;
        }
    }

    pub fn view(&self) -> View {
        self.view.borrow().clone()
    }

    /// Every change of the [`view`](Self::view).
    pub fn changes(&self) -> watch::Receiver<View> {
        self.view.clone()
    }

    /// Waits until Soloist does what `expected` describes. Tells whether it came to that.
    pub async fn until(&self, time: Duration, expected: impl FnMut(&View) -> bool) -> bool {
        let mut view = self.view.clone();
        matches!(timeout(time, view.wait_for(expected)).await, Ok(Ok(_)))
    }

    /// Plays `media`, or goes on with what was paused.
    pub async fn play(&self, media: Option<MediaUri>) -> Answer {
        self.tell(Command::Play(media)).await
    }

    pub async fn pause(&self) -> Answer {
        self.tell(Command::Pause).await
    }

    pub async fn next(&self) -> Answer {
        self.tell(Command::Next).await
    }

    pub async fn previous(&self) -> Answer {
        self.tell(Command::Previous).await
    }

    pub async fn seek(&self, position_ms: u64) -> Answer {
        self.tell(Command::Seek(position_ms)).await
    }

    pub async fn set_shuffle(&self, shuffle: bool) -> Answer {
        self.tell(Command::SetShuffle(shuffle)).await
    }

    pub async fn set_repeat(&self, repeat: Repeat) -> Answer {
        self.tell(Command::RepeatContext(repeat == Repeat::All))
            .await?;
        self.tell(Command::RepeatTrack(repeat == Repeat::One)).await
    }

    /// Plays `track` after the current one and what was queued before.
    pub async fn enqueue(&self, track: MediaUri) -> Answer {
        self.tell(Command::Enqueue(track)).await
    }

    /// Makes this computer the one that plays from its account.
    pub async fn activate(&self) -> Answer {
        self.tell(Command::Activate).await?;
        // Its volume is set right after that, before anything else is asked.
        self.until(PATIENCE, |view| view.is_active).await;
        Ok(())
    }

    /// Holds from the first sound on, also when nothing plays yet.
    pub async fn set_volume(&self, volume: Volume) -> Answer {
        self.ask(|answer| Request::SetVolume(volume, answer)).await
    }

    pub async fn set_muted(&self, muted: bool) -> Answer {
        self.ask(|answer| Request::SetMuted(muted, answer)).await
    }

    /// Turns it down to `limit` if it is louder. What is muted stays muted.
    pub async fn cap(&self, limit: Volume) -> Answer {
        self.ask(|answer| Request::Cap(limit, answer)).await
    }

    async fn tell(&self, command: Command) -> Answer {
        self.ask(|answer| Request::Do(command, answer)).await
    }

    async fn ask(&self, request: impl FnOnce(oneshot::Sender<Answer>) -> Request) -> Answer {
        if self.view.borrow().local.stage != LocalStage::Ready {
            return Err(SoloistError::NotReady);
        }
        let (sender, answer) = oneshot::channel();
        let sent = self.requests.send(request(sender));
        sent.map_err(|_| SoloistError::NotReady)?;
        match timeout(PATIENCE, answer).await {
            Ok(Ok(answer)) => answer,
            _ => Err(SoloistError::NoAnswer),
        }
    }
}

/// A command that Soloist has not answered yet.
#[derive(Debug)]
struct Waiting {
    name: &'static str,
    /// Nobody waits for what is asked from here.
    answer: Option<oneshot::Sender<Answer>>,
}

struct Service {
    config: Config,
    player: Player,
    view: watch::Sender<View>,
    requests: mpsc::UnboundedReceiver<Request>,
    waiting: VecDeque<Waiting>,
}

impl Service {
    async fn run(mut self, mut closing: watch::Receiver<bool>) {
        let mut program = None;
        tokio::select! {
            _ = closing.wait_for(|closing| *closing) => {}
            () = self.keep_running(&mut program) => {}
        }
        if let Some(program) = program {
            program.stop().await;
        }
    }

    async fn keep_running(&mut self, program: &mut Option<Program>) {
        let mut failures = 0;
        loop {
            let started = Instant::now();
            self.player.begin(process::device(&self.config.folder));
            let stage = self.run_once(program).await;
            *program = None;
            self.player.begin(process::device(&self.config.folder));
            self.player.set_stage(stage);
            self.publish();
            failures = if started.elapsed() > GOOD_RUN {
                0
            } else {
                failures + 1
            };
            let seconds = match stage {
                LocalStage::NotInstalled => 3,
                LocalStage::NoKey | LocalStage::Taken => 10,
                LocalStage::Expired => 60,
                _ => 1 << failures.min(6),
            };
            tracing::debug!(?stage, seconds, "Soloist does not run");
            sleep(self.config.pace * seconds).await;
        }
    }

    /// Returns why it ended.
    async fn run_once(&mut self, program: &mut Option<Program>) -> LocalStage {
        if let Some(orphan) = process::orphan(&self.config.folder) {
            // Its Otonari crashed, so nobody could stop it any more.
            orphan.stop().await;
        }
        let already = process::running(&self.config.folder);
        if let Some(address) = already
            && let Ok(connection) = Connection::open(address).await
        {
            // Somebody else started it, and may still need it.
            self.serve(connection, None).await;
            self.interrupted();
            return LocalStage::Failed;
        }
        let path = self.config.program.clone().or_else(process::find);
        let Some(path) = path.filter(|path| path.is_file()) else {
            return LocalStage::NotInstalled;
        };
        let (folder, name) = (&self.config.folder, &self.config.name);
        let started = Program::start(&path, folder, name, self.player.level.target());
        let program = match started {
            Ok(started) => program.insert(started),
            Err(error) => {
                tracing::warn!(
                    error = &error as &dyn std::error::Error,
                    "cannot start Soloist"
                );
                return LocalStage::Failed;
            }
        };
        match timeout(SLOWEST_START, self.connect(program)).await {
            Ok(Some(connection)) => {
                self.serve(connection, Some(program)).await;
                self.interrupted();
            }
            Ok(None) => {}
            Err(_) => {
                tracing::warn!("Soloist does not listen");
                return LocalStage::Failed;
            }
        }
        program.reason().await
    }

    /// Nothing that was asked before counts for the next run.
    fn interrupted(&mut self) {
        self.player.set_stage(LocalStage::Starting);
        self.publish();
        self.waiting.clear();
        while self.requests.try_recv().is_ok() {}
    }

    /// `None` when it has ended.
    async fn connect(&mut self, program: &mut Program) -> Option<Connection> {
        loop {
            if let Ok(connection) = Connection::open(program.address).await {
                return Some(connection);
            }
            if program.has_ended() {
                return None;
            }
            let knock = sleep(KNOCK);
            tokio::pin!(knock);
            loop {
                tokio::select! {
                    Some(line) = program.line() => self.player.printed(line),
                    () = &mut knock => break,
                }
            }
        }
    }

    async fn serve(&mut self, mut connection: Connection, mut program: Option<&mut Program>) {
        loop {
            let printed = async {
                match &mut program {
                    Some(program) => program.line().await,
                    None => std::future::pending().await,
                }
            };
            let done = tokio::select! {
                message = connection.next() => match message {
                    Some(message) => self.told(&mut connection, message).await,
                    None => return,
                },
                line = printed => match line {
                    Some(line) => {
                        self.player.printed(line);
                        Ok(())
                    }
                    None => return,
                },
                Some(request) = self.requests.recv() => {
                    self.asked(&mut connection, request).await
                }
                else => return,
            };
            if let Err(error) = done {
                let error = &error as &dyn std::error::Error;
                tracing::warn!(error, "the connection to Soloist broke");
                return;
            }
            self.publish();
        }
    }

    async fn told(&mut self, connection: &mut Connection, message: Message) -> Sent {
        match &message {
            Message::CommandResult { command } => self.answer(command, Ok(())),
            // Whether a jump gets a result of its own is not documented.
            Message::PositionSync { .. } => self.answer(Command::Seek(0).name(), Ok(())),
            Message::Error { message } => {
                let refused = SoloistError::Refused(message.clone());
                let asked = self.waiting.pop_front();
                if let Some(answer) = asked.and_then(|asked| asked.answer) {
                    let _ = answer.send(Err(refused));
                } else {
                    let error = &refused as &dyn std::error::Error;
                    tracing::warn!(error, "Soloist refused what nobody waits for");
                }
            }
            _ => {}
        }
        match self.player.told(message) {
            Some(volume) => self.adjust(connection, volume, None).await,
            None => Ok(()),
        }
    }

    fn answer(&mut self, name: &str, answer: Answer) {
        let position = self.waiting.iter().position(|one| one.name == name);
        let waiting = position.and_then(|position| self.waiting.remove(position));
        if let Some(sender) = waiting.and_then(|waiting| waiting.answer) {
            let _ = sender.send(answer);
        }
    }

    async fn asked(&mut self, connection: &mut Connection, request: Request) -> Sent {
        if request.is_given_up() {
            return Ok(());
        }
        let answer = match request {
            Request::Do(command, answer) => {
                return self.send(connection, command, Some(answer)).await;
            }
            Request::SetVolume(volume, answer) => {
                self.player.level.set(volume);
                answer
            }
            Request::SetMuted(muted, answer) => {
                self.player.level.mute(muted);
                answer
            }
            Request::Cap(limit, answer) => {
                if !self.player.level.cap(limit) {
                    let _ = answer.send(Ok(()));
                    return Ok(());
                }
                answer
            }
        };
        if self.player.is_active() {
            let target = self.player.level.target();
            return self.adjust(connection, target, Some(answer)).await;
        }
        // Until it plays here it may have the volume of another device.
        let _ = answer.send(Ok(()));
        Ok(())
    }

    async fn adjust(
        &mut self,
        connection: &mut Connection,
        volume: Volume,
        answer: Option<oneshot::Sender<Answer>>,
    ) -> Sent {
        let command = Command::SetVolume(volume.percent());
        self.send(connection, command, answer).await
    }

    async fn send(
        &mut self,
        connection: &mut Connection,
        command: Command,
        answer: Option<oneshot::Sender<Answer>>,
    ) -> Sent {
        // Whoever gave up will not get an answer to something else.
        self.waiting.retain(|one| {
            let answer = one.answer.as_ref();
            answer.is_none_or(|answer| !answer.is_closed())
        });
        self.waiting.push_back(Waiting {
            name: command.name(),
            answer,
        });
        connection.send(&command).await
    }

    fn publish(&self) {
        let new = self.player.view();
        self.view.send_if_modified(|view| {
            let is_new = *view != new;
            if is_new {
                *view = new;
            }
            is_new
        });
    }
}

type Sent = Result<(), tokio_tungstenite::tungstenite::Error>;
