//! What shows at once, and commands that overtake each other.

use crate::world::*;

const A_WHILE: Duration = Duration::from_millis(300);
const MEANWHILE: Duration = Duration::from_millis(100);

fn slow(home: &Home, room: &str, action: &'static str, delay: Duration) {
    let mut world = home.world.lock().unwrap();
    world.rooms.get_mut(room).unwrap().slow = Some((action, delay));
}

async fn play_and_pause(home: &Home, id: &str, play: Action) {
    let pause = async {
        tokio::time::sleep(MEANWHILE).await;
        home.execute(id, Action::Pause).await
    };
    let (play, pause) = tokio::join!(home.execute(id, play), pause);
    play.and(pause).unwrap();
}

fn play(media: &[String], who: &str) -> Action {
    let media: Vec<_> = media.iter().map(|uri| uri.parse().unwrap()).collect();
    Action::Play {
        media: media.try_into().unwrap(),
        profile: Some(profile(who)),
        mode: PlayMode::Now,
        within: None,
    }
}

/// Speakers send no events and are not asked without a reason.
async fn quiet() -> Home {
    let mut home = Home::set_up().await;
    let never = Duration::from_secs(60);
    home.config.sonos = otonari_sonos::monitor::Timing {
        silence: never,
        poll: never,
        check: never,
        ..home.config.sonos
    };
    home.engine.close().await;
    home.engine = Engine::start(home.config.clone()).unwrap();
    home.until(|state| state.outputs().len() == 2).await;
    home
}

#[tokio::test]
async fn every_command_shows_without_an_event() {
    let home = quiet().await;
    let office = output(OFFICE);
    let status = |state: &otonari_core::State| state.outputs()[&office].playback.status;
    home.execute(OFFICE, Action::Resume).await.unwrap();
    home.until(|state| status(state) == Status::Playing).await;
    let volume = Volume::new(31);
    home.execute(OFFICE, Action::SetVolume { volume })
        .await
        .unwrap();
    home.until(|state| state.outputs()[&office].volume == volume)
        .await;
    let leader = office.clone();
    home.execute(BEDROOM, Action::Join { leader })
        .await
        .unwrap();
    home.until(|state| state.outputs()[&output(BEDROOM)].follows == Some(office.clone()))
        .await;
    home.execute(BEDROOM, Action::Pause).await.unwrap();
    home.until(|state| status(state) != Status::Playing).await;
}

#[tokio::test]
async fn music_shows_before_the_whole_list_is_added() {
    let home = quiet().await;
    slow(&home, "RINCON_OFFICE", "AddMultipleURIsToQueue", MEANWHILE);
    let list = vec![uri("track", 'a'); 7];
    home.execute(OFFICE, play(&list, "sam")).await.unwrap();
    home.until(|state| {
        let office = &state.outputs()[&output(OFFICE)];
        office.playback.status == Status::Playing
    })
    .await;
    assert_eq!(plays(&home).1, "aaaaa");
    until_queued(&home, "aaaaaaa").await;
}

#[tokio::test]
async fn a_pause_reaches_music_that_is_being_prepared() {
    let home = Home::set_up().await;
    let track = || play(&[uri("track", 'a')], "sam");
    slow(&home, "RINCON_OFFICE", "AddMultipleURIsToQueue", A_WHILE);
    play_and_pause(&home, OFFICE, track()).await;
    assert_eq!(home.log(), [""; 0], "it never started");
    slow(&home, "RINCON_OFFICE", "Play", A_WHILE);
    for start in [track(), Action::Resume] {
        play_and_pause(&home, OFFICE, start).await;
        assert_eq!(
            home.log(),
            ["RINCON_OFFICE plays from 3", "RINCON_OFFICE Pause"]
        );
    }
    home.execute(OFFICE, track()).await.unwrap();
    assert!(home.world.lock().unwrap().rooms["RINCON_OFFICE"].playing);
}

fn plays(home: &Home) -> (bool, String) {
    let world = home.world.lock().unwrap();
    let office = &world.rooms["RINCON_OFFICE"];
    let letter = |uri: &String| uri.split("track%3a").nth(1).unwrap().chars().next();
    (
        office.playing,
        office.queue.iter().filter_map(letter).collect(),
    )
}

/// Clicks on `letters`, one after the other without waiting for the speaker.
async fn click(home: &Home, letters: &[char]) {
    let clicks = letters.iter().zip(0..).map(|(letter, before)| async move {
        tokio::time::sleep(MEANWHILE * before).await;
        let song = play(&[uri("track", *letter)], "sam");
        home.execute(OFFICE, song).await.unwrap();
    });
    futures::future::join_all(clicks).await;
}

#[tokio::test]
async fn the_last_of_several_songs_plays_without_the_ones_before() {
    let home = quiet().await;
    click(&home, &['a']).await;
    assert_eq!(home.log(), ["RINCON_OFFICE plays from 3"]);
    slow(&home, "RINCON_OFFICE", "AddMultipleURIsToQueue", A_WHILE);
    click(&home, &['b', 'c', 'd']).await;
    let once = ["RINCON_OFFICE Pause", "RINCON_OFFICE plays from 3"];
    assert_eq!(home.log(), once, "the old song ends, and only one starts");
    assert_eq!(plays(&home), (true, "d".into()));
}

#[tokio::test]
async fn nothing_starts_by_itself_after_a_pause() {
    let home = quiet().await;
    click(&home, &['a']).await;
    slow(&home, "RINCON_OFFICE", "AddMultipleURIsToQueue", A_WHILE);
    let pause = async {
        tokio::time::sleep(MEANWHILE * 2).await;
        home.execute(OFFICE, Action::Pause).await.unwrap();
    };
    tokio::join!(click(&home, &['b', 'c']), pause);
    let once = ["RINCON_OFFICE plays from 3", "RINCON_OFFICE Pause"];
    assert_eq!(home.log(), once);
    assert_eq!(plays(&home), (false, "c".into()));
    home.execute(OFFICE, Action::Resume).await.unwrap();
    assert!(plays(&home).0, "the last song waits for a click on play");
}

#[tokio::test]
async fn a_song_does_not_wait_for_a_long_list() {
    let just_started = A_WHILE;
    let being_added = Duration::from_millis(1300);
    for moment in [just_started, being_added] {
        let home = quiet().await;
        slow(&home, "RINCON_OFFICE", "AddMultipleURIsToQueue", MEANWHILE);
        let list = vec![uri("track", 'a'); 60];
        let song = async {
            tokio::time::sleep(moment).await;
            let clicked = Instant::now();
            click(&home, &['b']).await;
            clicked.elapsed()
        };
        let (list, took) = tokio::join!(home.execute(OFFICE, play(&list, "sam")), song);
        list.unwrap();
        assert!(took < Duration::from_millis(600), "{took:?}");
        tokio::time::sleep(A_WHILE).await;
        assert_eq!(plays(&home), (true, "b".into()), "the list is forgotten");
    }
}

async fn until_queued(home: &Home, letters: &str) {
    let grows = async {
        while plays(home).1 != letters {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let grows = tokio::time::timeout(Duration::from_secs(5), grows).await;
    assert!(grows.is_ok(), "{:?} instead of {letters}", plays(home));
}

#[tokio::test]
async fn a_long_list_grows_while_it_plays_until_the_engine_closes() {
    let home = quiet().await;
    let list: Vec<_> = ('a'..='j').map(|letter| uri("track", letter)).collect();
    home.execute(OFFICE, play(&list, "sam")).await.unwrap();
    assert_eq!(plays(&home), (true, "abcde".into()));
    until_queued(&home, "abcdefghij").await;
    assert_eq!(
        home.log(),
        ["RINCON_OFFICE plays from 3"],
        "without a break"
    );
    home.execute(OFFICE, play(&list, "sam")).await.unwrap();
    home.engine.close().await;
    tokio::time::sleep(A_WHILE).await;
    assert_eq!(plays(&home).1, "abcde");
}

#[tokio::test]
async fn a_list_goes_on_growing_when_the_next_choice_cannot_play() {
    let home = quiet().await;
    let list: Vec<_> = ('a'..='h').map(|letter| uri("track", letter)).collect();
    home.execute(OFFICE, play(&list, "sam")).await.unwrap();
    home.world.lock().unwrap().default_account_only = true;
    let song = play(&[uri("track", 'x')], "kids");
    home.execute(OFFICE, song).await.unwrap_err();
    until_queued(&home, "abcdefgh").await;
    assert!(plays(&home).0);
}

#[tokio::test]
async fn a_short_playlist_is_handed_over_as_a_whole_if_sonos_can_read_it() {
    let home = quiet().await;
    for (private_lists, length, queued, track) in [
        (false, 3, "abc", "2"),
        (false, 570, "bc", "1"),
        (true, 3, "bc", "1"),
    ] {
        home.world.lock().unwrap().private_lists = private_lists;
        let media = ['b', 'c'].map(|letter| uri("track", letter).parse().unwrap());
        let action = Action::Play {
            media: media.to_vec().try_into().unwrap(),
            profile: Some(profile("sam")),
            mode: PlayMode::Now,
            within: Some(Within {
                of: uri("playlist", 'p').parse().unwrap(),
                position: 1,
                length,
            }),
        };
        home.execute(OFFICE, action).await.unwrap();
        assert_eq!(plays(&home), (true, queued.into()));
        let world = home.world.lock().unwrap();
        assert_eq!(world.rooms["RINCON_OFFICE"].track, track);
    }
}

#[tokio::test]
async fn the_old_song_goes_on_when_the_new_one_cannot_play() {
    let home = quiet().await;
    click(&home, &['a']).await;
    home.log();
    home.world.lock().unwrap().default_account_only = true;
    let song = play(&[uri("track", 'b')], "kids");
    home.execute(OFFICE, song).await.unwrap_err();
    assert_eq!(plays(&home), (true, "a".into()));
}

#[tokio::test]
async fn a_pause_reaches_what_a_phone_is_about_to_play() {
    let home = Home::set_up().await;
    let _events = home.engine.subscribe();
    home.until(|state| state.outputs().contains_key(&output(PHONE)))
        .await;
    home.log();
    let pause = "sam: /me/player/pause?device_id=phone";
    let start = "sam: /me/player/play?device_id=phone";
    let list = || play(&[uri("playlist", 'p'), uri("track", 'a')], "sam");
    home.world.lock().unwrap().slow_spotify = Some(("/items", A_WHILE));
    play_and_pause(&home, PHONE, list()).await;
    assert_eq!(home.log(), [pause]);
    home.world.lock().unwrap().slow_spotify = Some(("/player/play", A_WHILE));
    for action in [list(), Action::Resume] {
        play_and_pause(&home, PHONE, action).await;
        assert_eq!(home.log(), [pause, start, pause]);
    }
}

#[tokio::test]
async fn a_shared_phone_can_be_paused_before_it_plays() {
    let home = Home::set_up().await;
    home.phone(true).await;
    home.world.lock().unwrap().slow_spotify = Some(("/items", A_WHILE));
    let list = [uri("playlist", 'p'), uri("track", 'a')];
    play_and_pause(&home, PHONE, play(&list, "sam")).await;
    assert_eq!(home.log(), [""; 0]);
}

#[tokio::test]
async fn a_phone_is_told_about_even_when_a_command_changed_nothing() {
    let home = Home::set_up().await;
    let _events = home.engine.subscribe();
    home.until(|state| state.outputs().contains_key(&output(PHONE)))
        .await;
    let (_, mut events) = home.engine.subscribe();
    tokio::time::sleep(Duration::from_secs(1)).await;
    while events.try_recv().is_ok() {}
    home.execute(PHONE, Action::Pause).await.unwrap();
    let told = async {
        loop {
            if let Event::OutputChanged { output } = events.recv().await.unwrap()
                && output.id == self::output(PHONE)
            {
                return;
            }
        }
    };
    let told = tokio::time::timeout(Duration::from_secs(5), told).await;
    told.expect("somebody still waits for the answer");
}

#[tokio::test]
async fn closing_ends_every_subscription() {
    let home = Home::set_up().await;
    let counts = || {
        let world = home.world.lock().unwrap();
        (world.subscribed, world.cancelled)
    };
    home.engine.close().await;
    let (subscribed, cancelled) = counts();
    assert!(subscribed >= 5, "{subscribed}");
    assert_eq!(subscribed, cancelled);
}
