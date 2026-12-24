//! Volume limits.

use std::num::NonZeroU32;

use crate::world::*;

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
async fn a_limit_holds_whatever_makes_the_sound() {
    let home = Home::set_up().await;
    home.turn("RINCON_OFFICE", 100);
    home.play(BEDROOM, &uri("playlist", 'p'), None)
        .await
        .unwrap();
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
    home.log();
    home.execute(OFFICE, Action::SetVolume { volume })
        .await
        .unwrap();
    assert_eq!(
        home.log(),
        ["RINCON_OFFICE volume 100"],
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
