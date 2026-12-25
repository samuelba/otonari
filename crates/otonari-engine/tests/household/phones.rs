//! Spotify Connect devices.

use crate::world::*;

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
        within: None,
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
    for action in [Action::Leave, Action::SetCrossfade { crossfade: true }] {
        let error = home.execute(PHONE, action).await.unwrap_err();
        assert!(matches!(error, EngineError::Unsupported(_)));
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

fn asked(home: &Home) -> Vec<String> {
    std::mem::take(&mut home.world.lock().unwrap().asked)
}

#[tokio::test]
async fn a_silent_household_is_not_asked_again_and_again() {
    let home = Home::set_up().await;
    let _events = home.engine.subscribe();
    home.until(|state| state.outputs().contains_key(&output(PHONE)))
        .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    asked(&home);
    tokio::time::sleep(Duration::from_secs(7)).await;
    let mut asked = asked(&home);
    asked.sort();
    assert_eq!(asked, ["kids: /me/player", "sam: /me/player"]);
    let state = home.engine.state();
    assert!(state.outputs().contains_key(&output(PHONE)));
}

#[tokio::test]
async fn a_phone_that_starts_to_play_shows_up_without_a_new_list() {
    let home = Home::set_up().await;
    home.world.lock().unwrap().on_phone.clear();
    let _events = home.engine.subscribe();
    tokio::time::sleep(Duration::from_secs(1)).await;
    {
        let mut world = home.world.lock().unwrap();
        world.on_phone = vec!["sam".into()];
        world.phone_plays = true;
    }
    asked(&home);
    let plays = async {
        while !home
            .engine
            .state()
            .outputs()
            .get(&output(PHONE))
            .is_some_and(|phone| phone.playback.status == Status::Playing)
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let plays = tokio::time::timeout(Duration::from_secs(8), plays).await;
    assert!(plays.is_ok(), "it never showed up");
    assert!(!asked(&home).contains(&"sam: /me/player/devices".into()));
    home.log();
    home.execute(PHONE, Action::Pause).await.unwrap();
    assert_eq!(home.log(), ["sam: /me/player/pause?device_id=phone"]);
}

#[tokio::test]
async fn a_used_up_allowance_outlives_the_engine_and_hides_no_phone() {
    let mut home = Home::set_up().await;
    home.phone(true).await;
    let playlists = Query::Playlists { offset: 0 };
    home.world.lock().unwrap().used_up = vec!["/me/playlists", "/me/player/devices"];
    let (sam, kids) = (profile("sam"), profile("kids"));
    home.engine.ask(&sam, &playlists).await.unwrap_err();
    asked(&home);
    let error = home.engine.ask(&kids, &playlists).await.unwrap_err();
    let error = error.to_string();
    assert_eq!(error, "Spotify is taking a break, back in 44 min");
    home.engine.ask(&sam, &Query::TopArtists).await.unwrap();
    assert_eq!(asked(&home), ["sam: /me/top/artists"]);

    let _events = home.engine.subscribe();
    tokio::time::sleep(Duration::from_secs(1)).await;
    let state = home.engine.state();
    assert!(state.outputs().contains_key(&output(PHONE)));

    home.engine.close().await;
    home.engine = Engine::start(home.config.clone()).unwrap();
    asked(&home);
    home.engine.ask(&sam, &playlists).await.unwrap_err();
    let again = asked(&home).contains(&"sam: /me/playlists".into());
    assert!(!again, "it is remembered");
    let other = CLIENT.replace('0', "f").parse().unwrap();
    home.engine.set_client_id(other).unwrap();
    home.world.lock().unwrap().used_up.clear();
    home.log_in(&sam, "sam").await.unwrap();
    home.engine.ask(&sam, &playlists).await.unwrap();
}

#[tokio::test]
async fn damaged_notes_about_the_allowance_are_ignored() {
    let mut home = Home::set_up().await;
    home.engine.close().await;
    std::fs::write(home.directory.path().join("quota.json"), "{").unwrap();
    home.engine = Engine::start(home.config.clone()).unwrap();
    let sam = profile("sam");
    home.engine.ask(&sam, &Query::TopArtists).await.unwrap();
}

#[tokio::test]
async fn a_quiet_phone_does_not_get_louder_when_nobody_tells_its_volume() {
    let home = Home::set_up().await;
    home.world.lock().unwrap().phone_volume = 10;
    home.phone(true).await;
    home.world.lock().unwrap().used_up = vec!["/me/player/devices"];
    home.play(PHONE, &uri("playlist", 'p'), Some("kids"))
        .await
        .unwrap();
    assert_eq!(home.world.lock().unwrap().phone_volume, 10);
    let volume = Volume::MAX;
    home.execute(PHONE, Action::SetVolume { volume })
        .await
        .unwrap();
    let limit = Volume::new(25);
    home.until(|state| state.outputs()[&output(PHONE)].volume == limit)
        .await;
}

#[tokio::test]
async fn the_buttons_work_while_nobody_tells_what_plays() {
    let home = Home::set_up().await;
    home.world.lock().unwrap().phone_plays = true;
    let _events = home.engine.subscribe();
    let shows = |status| {
        home.until(move |state| {
            let phone = state.outputs().get(&output(PHONE));
            phone.is_some_and(|phone| phone.playback.status == status)
        })
    };
    shows(Status::Playing).await;
    home.world.lock().unwrap().used_up = vec!["/me/player"];
    let _more = home.engine.subscribe();
    tokio::time::sleep(Duration::from_secs(1)).await;
    for (action, status) in [
        (Action::Pause, Status::Paused),
        (Action::Resume, Status::Playing),
    ] {
        home.execute(PHONE, action).await.unwrap();
        shows(status).await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        shows(status).await;
    }
    home.execute(PHONE, Action::Next).await.unwrap();
    let phone = home.engine.state().outputs()[&output(PHONE)].clone();
    assert_eq!(phone.playback.item, None, "nobody knows which song it is");
}
