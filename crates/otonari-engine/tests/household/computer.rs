//! Playing on this computer.

use otonari_core::{LocalStage, Repeat, State};

use crate::fake::DEVICE;
use crate::world::*;

const OTHER_APP: &str = "spotify:track:0000000000000000000009";

fn stage(state: &State) -> LocalStage {
    state.local().unwrap().stage
}

fn status(state: &State) -> Status {
    let computer = state.outputs().get(&output(COMPUTER));
    computer.map_or(Status::Stopped, |computer| computer.playback.status)
}

/// With this computer paired with `account`, and everybody quiet.
async fn paired(account: &str) -> Home {
    let home = Home::set_up().await;
    home.computer.pair(account);
    home.engine.play_here(true).await.unwrap();
    let id = output(COMPUTER);
    home.until(|state| state.outputs().contains_key(&id)).await;
    home
}

/// What this computer was asked for, without the volume: that is made sure of now and then.
fn told(home: &Home) -> Vec<String> {
    let log = std::mem::take(&mut home.computer.world().log);
    let is_volume = |line: &String| line.starts_with("set_volume");
    log.into_iter().filter(|line| !is_volume(line)).collect()
}

#[tokio::test]
async fn it_plays_only_once_somebody_wants_that() {
    let home = Home::set_up().await;
    let state = home.engine.state();
    assert_eq!(stage(&state), LocalStage::Off);
    assert!(!state.outputs().contains_key(&output(COMPUTER)));
    assert!(!home.computer.has("started"));
    let error = home.execute(COMPUTER, Action::Resume).await.unwrap_err();
    assert!(matches!(error, EngineError::UnknownOutput(_)));

    home.engine.play_here(true).await.unwrap();
    home.until(|state| stage(state) == LocalStage::Ready).await;
    home.engine.play_here(true).await.unwrap();
    home.engine.play_here(false).await.unwrap();
    let state = home.engine.state();
    assert_eq!(stage(&state), LocalStage::Off);
    assert!(!state.outputs().contains_key(&output(COMPUTER)));
    assert!(home.computer.has("stopped"));
}

#[tokio::test]
async fn spotify_moves_the_music_here_and_then_it_is_told_directly() {
    let home = paired("sam").await;
    assert_eq!(status(&home.engine.state()), Status::Stopped);
    let playlist = uri("playlist", 'p');
    home.play(COMPUTER, &playlist, Some("sam")).await.unwrap();
    let state = home.engine.state();
    assert_eq!(status(&state), Status::Playing);
    let computer = &state.outputs()[&output(COMPUTER)];
    assert_eq!(computer.playback.profile, Some(profile("sam")));
    let started = format!("sam: /me/player/play?device_id={DEVICE}");
    assert_eq!(home.log(), std::slice::from_ref(&started));
    told(&home);

    home.play(COMPUTER, &playlist, None).await.unwrap();
    assert_eq!(home.log(), [""; 0]);
    assert_eq!(told(&home), [format!("play {playlist}")]);

    let media = [uri("track", 'a'), uri("track", 'b')];
    let media = media.map(|one| one.parse().unwrap()).to_vec();
    let action = Action::Play {
        media: media.try_into().unwrap(),
        profile: None,
        mode: PlayMode::Now,
        within: None,
    };
    home.execute(COMPUTER, action).await.unwrap();
    assert_eq!(home.log(), [started]);
    home.queue(COMPUTER, "sam", PlayMode::Next).await.unwrap();
    assert_eq!(told(&home), [format!("add_to_queue {}", uri("track", 'b'))]);
    let queue = home.engine.queue(&output(COMPUTER)).await.unwrap();
    assert!(queue.read_only);
    assert_eq!((queue.items.len(), queue.current), (2, Some(1)));
}

#[tokio::test]
async fn everybody_plays_from_their_own_account() {
    let home = paired("sam").await;
    let track = uri("track", 'a');
    let error = home.play(COMPUTER, &track, Some("kids")).await.unwrap_err();
    assert!(matches!(error, EngineError::OtherAccountHere(name) if name == "Kids"));
    let error = home.queue(COMPUTER, "sam", PlayMode::Last).await;
    assert!(matches!(error, Err(EngineError::Unsupported(_))));
    assert_eq!(told(&home), [""; 0]);
    assert_eq!(home.log(), [""; 0]);
}

#[tokio::test]
async fn an_account_that_is_not_told_is_looked_up() {
    let home = paired("").await;
    home.world.lock().unwrap().on_computer = vec!["sam".into()];
    let track = uri("track", 'a');
    let error = home.play(COMPUTER, &track, Some("kids")).await.unwrap_err();
    assert!(matches!(error, EngineError::OtherAccountHere(_)));
    home.play(COMPUTER, &track, Some("sam")).await.unwrap();
    assert_eq!(home.log().len(), 1);

    let _events = home.engine.subscribe();
    let sam = Some(profile("sam"));
    home.until(|state| {
        let computer = &state.outputs()[&output(COMPUTER)];
        computer.playback.profile == sam
    })
    .await;
    home.until(|state| state.outputs().contains_key(&output(PHONE)))
        .await;
    let connect = |id: &&OutputId| matches!(id, OutputId::Connect(_));
    let state = home.engine.state();
    let devices: Vec<_> = state.outputs().keys().filter(connect).collect();
    assert_eq!(
        devices,
        [&output(PHONE)],
        "this computer is no other device"
    );
}

#[tokio::test]
async fn a_limit_holds_here_too() {
    let home = paired("kids").await;
    let volume = || home.engine.state().outputs()[&output(COMPUTER)].volume;
    let engine = &home.engine;
    let set = |percent| Action::SetVolume {
        volume: Volume::new(percent),
    };
    engine.set_volume_cap(&profile("kids"), None).await.unwrap();
    home.execute(COMPUTER, set(60)).await.unwrap();
    assert_eq!(volume(), Volume::new(60));
    let cap = Some(Volume::new(25));
    engine.set_volume_cap(&profile("kids"), cap).await.unwrap();
    home.until(|_| volume() == Volume::new(25)).await;
    home.execute(COMPUTER, set(80)).await.unwrap();
    assert_eq!(volume(), Volume::new(25));

    home.computer.world().jumps = true;
    let album = uri("album", 'l');
    home.play(COMPUTER, &album, None).await.unwrap();
    home.play(COMPUTER, &album, None).await.unwrap();
    home.until(|_| home.computer.world().volume == 25).await;
    assert_eq!(volume(), Volume::new(25), "the jump was taken back");
    home.execute(COMPUTER, Action::SetMuted { muted: true })
        .await
        .unwrap();
    assert_eq!(home.computer.world().volume, 0);
    assert!(engine.state().outputs()[&output(COMPUTER)].muted);
    home.execute(COMPUTER, Action::SetMuted { muted: false })
        .await
        .unwrap();
    assert_eq!(home.computer.world().volume, 25);
}

#[tokio::test]
async fn a_pause_reaches_music_that_is_on_its_way() {
    let home = paired("sam").await;
    let slow = Duration::from_millis(200);
    home.world.lock().unwrap().slow_spotify = Some(("/play", slow));
    let playlist = uri("playlist", 'p');
    let start = home.play(COMPUTER, &playlist, None);
    let pause = async {
        tokio::time::sleep(slow / 2).await;
        home.execute(COMPUTER, Action::Pause).await
    };
    let (started, paused) = tokio::join!(start, pause);
    started.unwrap();
    paused.unwrap();
    assert_eq!(home.log().len(), 1);
    assert_eq!(home.computer.world().status, "paused");
    assert_eq!(status(&home.engine.state()), Status::Paused);
}

#[tokio::test]
async fn what_makes_no_sense_changes_nothing() {
    let home = paired("sam").await;
    home.execute(COMPUTER, Action::Pause).await.unwrap();
    for action in [
        Action::Next,
        Action::Previous,
        Action::Seek { position_ms: 5 },
        Action::Leave,
        Action::ClearQueue,
        Action::SetCrossfade { crossfade: true },
    ] {
        let error = home.execute(COMPUTER, action).await.unwrap_err();
        assert!(matches!(error, EngineError::Unsupported(_)), "{error}");
    }
    assert_eq!(told(&home), [""; 0]);
}

#[tokio::test]
async fn it_goes_on_with_what_played_last() {
    let home = paired("sam").await;
    home.execute(COMPUTER, Action::Resume).await.unwrap();
    let state = home.engine.state();
    assert_eq!(status(&state), Status::Playing);
    let item = state.outputs()[&output(COMPUTER)].playback.item.clone();
    assert_eq!(item.unwrap().uri, OTHER_APP.parse().ok());
    home.execute(COMPUTER, Action::Pause).await.unwrap();
    assert_eq!(status(&home.engine.state()), Status::Paused);
    for action in [
        Action::Next,
        Action::Previous,
        Action::Seek { position_ms: 5 },
        Action::SetShuffle { shuffle: true },
        Action::SetRepeat {
            repeat: Repeat::All,
        },
        Action::StartSleepTimer {
            minutes: 1.try_into().unwrap(),
        },
        Action::CancelSleepTimer,
    ] {
        home.execute(COMPUTER, action).await.unwrap();
    }
    assert_eq!(
        told(&home),
        [
            "activate",
            "play",
            "pause",
            "skip_next",
            "skip_prev",
            "seek 5",
            "set_shuffle true",
            "set_repeat_context true",
            "set_repeat_track false",
        ]
    );
}

#[tokio::test]
async fn it_starts_again_with_otonari_as_loud_as_before() {
    let home = paired("sam").await;
    let volume = Volume::new(35);
    home.execute(COMPUTER, Action::SetVolume { volume })
        .await
        .unwrap();
    home.engine.close().await;
    assert!(home.computer.has("stopped"));
    let settings = home.config.store.settings().unwrap();
    assert!(settings.local.enabled);
    assert_eq!(settings.local.volume, volume);

    let engine = Engine::start(home.config.clone()).unwrap();
    let begun = Instant::now();
    let id = output(COMPUTER);
    while engine.state().outputs().get(&id).map(|one| one.volume) != Some(volume) {
        assert!(begun.elapsed() < Duration::from_secs(5));
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test]
async fn a_server_does_not_play_itself() {
    let home = Home::new().await;
    home.engine.close().await;
    let config = Config {
        local: None,
        ..home.config.clone()
    };
    let engine = Engine::start(config).unwrap();
    assert_eq!(engine.state().local(), None);
    let error = engine.play_here(true).await.unwrap_err();
    assert!(matches!(error, EngineError::Unsupported(_)));
}

#[tokio::test]
async fn a_limit_holds_when_somebody_else_starts_the_music() {
    let home = Home::set_up().await;
    let volume = Volume::new(80);
    let mut settings = home.engine.settings();
    settings.local.volume = volume;
    settings.local.enabled = true;
    home.engine.close().await;
    home.config.store.save_settings(&settings).unwrap();
    home.computer.pair("kids");
    home.computer.world().logged_in = false;
    let engine = Engine::start(home.config.clone()).unwrap();
    let stage_of = || stage(&engine.state());
    let begun = Instant::now();
    while stage_of() != LocalStage::Unpaired {
        assert!(begun.elapsed() < Duration::from_secs(5));
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    home.computer
        .elsewhere(|computer| computer.logged_in = true);
    home.computer.elsewhere(|computer| {
        computer.active = true;
        computer.status = "playing";
    });
    while home.computer.world().volume != 25 {
        assert!(begun.elapsed() < Duration::from_secs(5));
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test]
async fn a_limit_does_not_unmute() {
    let home = paired("kids").await;
    let kids = profile("kids");
    let volume = Volume::new(60);
    home.engine.set_volume_cap(&kids, None).await.unwrap();
    for action in [
        Action::SetVolume { volume },
        Action::Resume,
        Action::SetMuted { muted: true },
    ] {
        home.execute(COMPUTER, action).await.unwrap();
    }
    let cap = Volume::new(25);
    home.engine.set_volume_cap(&kids, Some(cap)).await.unwrap();
    home.execute(COMPUTER, Action::Next).await.unwrap();
    let computer = home.engine.state().outputs()[&output(COMPUTER)].clone();
    assert_eq!((computer.volume, computer.muted), (cap, true));
    assert_eq!(home.computer.world().volume, 0);
}

#[tokio::test]
async fn a_limit_outlives_the_login() {
    let home = paired("kids").await;
    home.execute(COMPUTER, Action::Resume).await.unwrap();
    home.world.lock().unwrap().ended = vec!["kids".into()];
    let _events = home.engine.subscribe();
    home.until(|state| !state.profiles()[&profile("kids")].has_spotify)
        .await;
    // What Soloist was asked for last does not count any more.
    tokio::time::sleep(Duration::from_millis(3100)).await;
    home.computer.elsewhere(|computer| computer.volume = 80);
    let loud = Volume::new(80);
    home.until(|state| state.outputs()[&output(COMPUTER)].volume == loud)
        .await;
    home.play(COMPUTER, &uri("album", 'l'), None).await.unwrap();
    assert_eq!(home.computer.world().volume, 25);
}

#[tokio::test]
async fn music_that_starts_late_is_paused_too() {
    let home = paired("sam").await;
    let slow = Duration::from_millis(200);
    {
        let mut world = home.world.lock().unwrap();
        world.slow_spotify = Some(("/play", slow));
        world.cannot_start = true;
    }
    let playlist = uri("playlist", 'p');
    let start = home.play(COMPUTER, &playlist, None);
    let pause = async {
        tokio::time::sleep(slow / 2).await;
        home.execute(COMPUTER, Action::Pause).await
    };
    let (started, paused) = tokio::join!(start, pause);
    started.unwrap_err();
    paused.unwrap();
    let plays = |computer: &mut crate::fake::World| {
        computer.active = true;
        computer.status = "playing";
    };
    home.computer.elsewhere(plays);
    home.until(|_| home.computer.world().status == "paused")
        .await;
    home.computer.elsewhere(plays);
    home.until(|state| status(state) == Status::Playing).await;
    tokio::time::sleep(slow / 2).await;
    assert_eq!(home.computer.world().status, "playing", "only once");
}

#[tokio::test]
async fn a_new_queue_is_told() {
    let home = paired("sam").await;
    home.execute(COMPUTER, Action::Resume).await.unwrap();
    let (_, mut events) = home.engine.subscribe();
    let next = serde_json::json!({"uid": "1", "source": "queue", "item": {
        "uri": OTHER_APP, "decorations": {"identity": {"name": "Next"}},
    }});
    let changed = serde_json::json!({"type": "queue_changed", "upcoming": [next]});
    home.computer.events().send(changed).unwrap();
    let told =
        async { while !matches!(events.recv().await.unwrap(), Event::QueueChanged { .. }) {} };
    let told = tokio::time::timeout(Duration::from_secs(5), told).await;
    told.unwrap();
    let queue = home.engine.queue(&output(COMPUTER)).await.unwrap();
    assert_eq!(queue.items.last().unwrap().title, "Next");
}
