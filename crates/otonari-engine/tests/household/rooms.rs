//! People, their accounts and their rooms.

use crate::world::*;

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
        computer: _computer,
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
    home.execute(BEDROOM, Action::Resume).await.unwrap();
    for _ in 0..2 {
        home.execute(BEDROOM, Action::Pause).await.unwrap();
    }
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
            "RINCON_OFFICE plays from ",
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
