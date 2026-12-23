//! Starting, controlling and stopping a Soloist that makes no sound.

mod fake;

use std::fs;
use std::time::{Duration, Instant};

use fake::{Fake, listen, write_program};
use otonari_core::{LocalStage, Repeat, Status, Volume};
use otonari_soloist::{Soloist, SoloistError, View};
use tokio::net::TcpListener;

const TRACK: &str = "spotify:track:0000000000000000000001";
const NEXT: &str = "spotify:track:0000000000000000000002";
const SOON: Duration = Duration::from_secs(5);
const QUIET: Volume = Volume::new(20);

async fn wait(soloist: &Soloist, expected: impl FnMut(&View) -> bool) -> View {
    let came = soloist.until(SOON, expected).await;
    assert!(came, "{:?}", soloist.view());
    soloist.view()
}

async fn at_stage(soloist: &Soloist, stage: LocalStage) -> View {
    wait(soloist, |view| view.local.stage == stage).await
}

async fn ready(fake: &Fake) -> Soloist {
    let soloist = Soloist::start(fake.config(), QUIET);
    let known = |view: &View| view.local.stage == LocalStage::Ready && view.account.is_some();
    wait(&soloist, known).await;
    soloist
}

#[tokio::test]
async fn it_starts_and_ends_with_otonari() {
    let fake = Fake::new("sam.b");
    let soloist = ready(&fake).await;
    let view = wait(&soloist, |view| view.device.is_some()).await;
    assert_eq!(view.account.as_deref(), Some("sam.b"));
    assert_eq!(view.device.unwrap().as_str(), fake::DEVICE);
    assert!(view.local.until.is_some());
    assert_eq!(
        view.playback.status,
        Status::Stopped,
        "another device plays"
    );
    assert_eq!(view.volume, QUIET);
    let started = fs::read_to_string(fake.folder.path().join("started")).unwrap();
    assert!(started.contains("-n Otonari"), "{started}");
    assert!(started.contains("--initial-volume 20"), "{started}");
    soloist.close().await;
    assert!(fake.has("stopped"));
    assert_eq!(soloist.pause().await, Err(SoloistError::NotReady));
}

#[tokio::test]
async fn music_plays_no_louder_than_asked_for() {
    let fake = Fake::new("sam");
    fake.world().jumps = true;
    let soloist = ready(&fake).await;
    soloist.play(Some(TRACK.parse().unwrap())).await.unwrap();
    let view = wait(&soloist, |view| view.playback.status == Status::Playing).await;
    assert_eq!(view.playback.item.unwrap().uri.unwrap().to_string(), TRACK);
    soloist.pause().await.unwrap();
    wait(&soloist, |view| view.playback.status == Status::Paused).await;
    assert_eq!(fake.world().volume, 18, "the jump to 100 was taken back");
    assert_eq!(soloist.view().volume, QUIET);
}

#[tokio::test]
async fn commands_reach_it() {
    let fake = Fake::new("sam");
    let soloist = ready(&fake).await;
    soloist.set_volume(Volume::new(30)).await.unwrap();
    assert!(fake.world().log.is_empty(), "it is not in use yet");
    soloist.activate().await.unwrap();
    soloist.play(None).await.unwrap();
    soloist.enqueue(NEXT.parse().unwrap()).await.unwrap();
    let view = wait(&soloist, |view| view.queue.items.len() == 2).await;
    assert_eq!(view.queue.current, Some(1));
    soloist.seek(60_000).await.unwrap();
    assert_eq!(soloist.view().playback.position_ms, 60_000);
    soloist.next().await.unwrap();
    let is_next = |view: &View| {
        let item = view.playback.item.as_ref();
        item.is_some_and(|item| item.uri == NEXT.parse().ok())
    };
    assert_eq!(wait(&soloist, is_next).await.playback.position_ms, 0);
    soloist.previous().await.unwrap();
    soloist.set_shuffle(true).await.unwrap();
    soloist.set_repeat(Repeat::One).await.unwrap();
    soloist.set_muted(true).await.unwrap();
    let view = soloist.view();
    assert_eq!((view.volume, view.muted), (Volume::new(30), true));
    soloist.set_muted(false).await.unwrap();
    // Each start makes sure of the volume.
    let mut log = fake.world().log.clone();
    assert_eq!(log[..3], ["activate", "set_volume 30", "play"]);
    assert_eq!(log.last().unwrap(), "set_volume 30");
    log.retain(|line| line != "set_volume 30");
    let expected = [
        "activate",
        "play",
        "add_to_queue spotify:track:0000000000000000000002",
        "seek 60000",
        "skip_next",
        "skip_prev",
        "set_shuffle true",
        "set_repeat_context false",
        "set_repeat_track true",
        "set_volume 0",
    ];
    assert_eq!(log, expected);
    assert_eq!(fake.world().volume, 25);
}

#[tokio::test]
async fn a_refusal_reaches_whoever_asked() {
    let fake = Fake::new("sam");
    let soloist = ready(&fake).await;
    fake.world().refuses = Some("play");
    let refused = SoloistError::Refused("not now".into());
    assert_eq!(soloist.play(None).await, Err(refused));
    assert_eq!(soloist.pause().await, Ok(()));
}

#[tokio::test]
async fn what_other_apps_do_is_seen() {
    let fake = Fake::new("sam");
    let soloist = ready(&fake).await;
    fake.elsewhere(|world| {
        world.active = true;
        world.status = "playing";
    });
    wait(&soloist, |view| {
        view.is_active && view.playback.item.is_some()
    })
    .await;
    fake.elsewhere(|world| {
        world.logged_in = false;
        world.active = false;
    });
    let view = at_stage(&soloist, LocalStage::Unpaired).await;
    assert!(!view.is_active);
    assert_eq!(soloist.play(None).await, Err(SoloistError::NotReady));
}

#[tokio::test]
async fn it_comes_back_after_a_crash() {
    let fake = Fake::new("sam");
    let soloist = ready(&fake).await;
    soloist.set_volume(Volume::new(35)).await.unwrap();
    fs::write(fake.folder.path().join("crash"), "").unwrap();
    let started = fake.folder.path().join("started");
    let begun = Instant::now();
    while fs::read_to_string(&started).unwrap().lines().count() < 2 {
        assert!(begun.elapsed() < SOON, "it was not started again");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let view = at_stage(&soloist, LocalStage::Ready).await;
    assert_eq!(view.volume, Volume::new(35));
}

#[tokio::test]
async fn what_is_missing_is_told_and_noticed_once_it_is_there() {
    let fake = Fake::new("sam");
    let program = fake.folder.path().join("soloist");
    let works = fs::read_to_string(&program).unwrap();
    fs::remove_file(&program).unwrap();
    let soloist = Soloist::start(fake.config(), QUIET);
    at_stage(&soloist, LocalStage::NotInstalled).await;
    for (script, stage) in [
        (
            "echo 'Run soloist setup-api-key first.' >&2; exit 1",
            LocalStage::NoKey,
        ),
        (
            "echo 'another session is running for data directory x' >&2; exit 1",
            LocalStage::Taken,
        ),
        ("exit 10", LocalStage::Expired),
        ("exit 3", LocalStage::Failed),
    ] {
        write_program(&program, &format!("#!/bin/sh\n{script}\n"));
        at_stage(&soloist, stage).await;
    }
    write_program(&program, &works);
    at_stage(&soloist, LocalStage::Ready).await;
}

#[tokio::test]
async fn one_that_already_runs_is_used_and_left_alone() {
    let fake = Fake::new("sam");
    let other = Fake::new("sam");
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let folder = fake.folder.path();
    fs::write(folder.join("ws.addr"), "127.0.0.1").unwrap();
    fs::write(folder.join("ws.port"), port.to_string()).unwrap();
    fs::write(folder.join(".device_id"), fake::DEVICE).unwrap();
    let serving = tokio::spawn(listen(listener, other.share(), other.events()));
    let soloist = Soloist::start(fake.config(), QUIET);
    let view = at_stage(&soloist, LocalStage::Ready).await;
    assert_eq!(view.account, None);
    assert_eq!(view.device.unwrap().as_str(), fake::DEVICE);
    soloist.close().await;
    assert!(!fake.has("started") && !serving.is_finished());
    serving.abort();

    // It has ended without tidying up.
    let soloist = Soloist::start(fake.config(), QUIET);
    at_stage(&soloist, LocalStage::Ready).await;
    assert!(fake.has("started"));
}

#[tokio::test]
async fn nothing_waits_for_the_next_run() {
    let fake = Fake::new("sam");
    let soloist = ready(&fake).await;
    fake.world().hangs_up = true;
    // The program itself is given a few seconds to end.
    let at_once = Duration::from_secs(1);
    let is_over = |view: &View| view.local.stage != LocalStage::Ready;
    assert!(soloist.until(at_once, is_over).await);
    assert_eq!(soloist.play(None).await, Err(SoloistError::NotReady));
    assert!(fake.world().log.is_empty());
}

#[tokio::test]
async fn one_that_a_crash_left_behind_is_replaced() {
    let fake = Fake::new("sam");
    let program = fake.folder.path().join("soloist");
    // The shell between them ends at once, so nobody looks after it any more.
    let left = format!(
        "'{}' -n Otonari --integrator-name otonari --ws 127.0.0.1:0 >/dev/null 2>&1 &",
        program.display()
    );
    let status = std::process::Command::new("sh")
        .args(["-c", &left])
        .status();
    assert!(status.unwrap().success());
    let begun = Instant::now();
    while !fake.has("started") {
        assert!(begun.elapsed() < SOON);
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let left = fs::read_to_string(fake.folder.path().join("soloist.pid")).unwrap();
    let soloist = ready(&fake).await;
    assert!(fake.has("stopped"));
    let now = fs::read_to_string(fake.folder.path().join("soloist.pid")).unwrap();
    assert_ne!(left, now);
    soloist.close().await;
}
