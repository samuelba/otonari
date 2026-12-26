//! What is still known after a new start.

use std::path::PathBuf;

use crate::world::*;

async fn restart(home: &mut Home) {
    home.engine.close().await;
    home.engine = Engine::start(home.config.clone()).unwrap();
    home.world.lock().unwrap().asked.clear();
}

async fn with_cache() -> Home {
    let mut home = Home::set_up().await;
    home.config.cache = Some(home.directory.path().join("cache"));
    restart(&mut home).await;
    home
}

fn lists_of(home: &Home, who: &str) -> PathBuf {
    home.directory.path().join("cache/lists").join(who)
}

/// Who asked for one of the lists, without what the engine asks by itself.
fn asked(home: &Home) -> Vec<String> {
    let asked = std::mem::take(&mut home.world.lock().unwrap().asked);
    let is_list = |path: &String| path.ends_with("/top/artists") || path.ends_with("/me/playlists");
    asked.into_iter().filter(is_list).collect()
}

#[tokio::test]
async fn lists_that_rarely_change_are_not_asked_for_again() {
    let mut home = with_cache().await;
    let sam = profile("sam");
    let playlists = Query::Playlists { offset: 0 };
    let artists = home.engine.ask(&sam, &Query::TopArtists).await.unwrap();
    home.engine.ask(&sam, &playlists).await.unwrap();
    restart(&mut home).await;
    let again = home.engine.ask(&sam, &Query::TopArtists).await.unwrap();
    assert_eq!(again, artists);
    home.engine.ask(&sam, &playlists).await.unwrap();
    assert_eq!(asked(&home), ["sam: /me/playlists"]);
    let kids = profile("kids");
    home.engine.ask(&kids, &Query::TopArtists).await.unwrap();
    assert_eq!(asked(&home), ["kids: /me/top/artists"], "not Sam's");
}

#[tokio::test]
async fn nothing_is_left_of_a_library_after_logging_out() {
    let home = with_cache().await;
    let (sam, kids) = (profile("sam"), profile("kids"));
    for who in [&sam, &kids] {
        home.engine.ask(who, &Query::TopArtists).await.unwrap();
    }
    assert!(lists_of(&home, "sam").exists());
    home.engine.log_out(&sam).unwrap();
    assert!(!lists_of(&home, "sam").exists());
    assert!(lists_of(&home, "kids").exists());
    let error = home.engine.ask(&sam, &Query::TopArtists).await;
    assert!(matches!(error, Err(EngineError::NotLoggedIn(_))));
}

#[tokio::test]
async fn nothing_is_left_of_a_library_after_the_login_ended() {
    let home = with_cache().await;
    let sam = profile("sam");
    home.engine.ask(&sam, &Query::TopArtists).await.unwrap();
    home.world.lock().unwrap().ended.push("sam".into());
    let playlists = Query::Playlists { offset: 0 };
    home.engine.ask(&sam, &playlists).await.unwrap_err();
    assert!(!lists_of(&home, "sam").exists());
}

#[tokio::test]
async fn another_account_does_not_get_the_old_lists() {
    let home = with_cache().await;
    let sam = profile("sam");
    home.engine.ask(&sam, &Query::TopArtists).await.unwrap();
    home.log_in(&sam, "sam2").await.unwrap();
    asked(&home);
    home.engine.ask(&sam, &Query::TopArtists).await.unwrap();
    assert_eq!(asked(&home), ["sam2: /me/top/artists"]);
}

#[tokio::test]
async fn an_answer_after_logging_out_is_not_kept() {
    let home = with_cache().await;
    let sam = profile("sam");
    let slow = Duration::from_millis(200);
    home.world.lock().unwrap().slow_spotify = Some(("/top/artists", slow));
    let ask = home.engine.ask(&sam, &Query::TopArtists);
    let log_out = async {
        tokio::time::sleep(slow / 2).await;
        home.engine.log_out(&sam).unwrap();
    };
    let (answer, ()) = tokio::join!(ask, log_out);
    answer.unwrap();
    assert!(!lists_of(&home, "sam").exists());
}

#[tokio::test]
async fn a_mood_without_all_its_playlists_is_asked_for_again() {
    let home = with_cache().await;
    let sam = profile("sam");
    let mood = Query::Mood {
        mood: otonari_core::Mood::Chill,
        offset: 0,
    };
    for (is_down, is_kept) in [(true, false), (false, true)] {
        home.world.lock().unwrap().links_are_down = is_down;
        home.engine.ask(&sam, &mood).await.unwrap();
        assert_eq!(lists_of(&home, "sam").exists(), is_kept);
    }
}

#[tokio::test]
async fn covers_of_a_queue_are_kept_and_those_of_a_radio_are_not() {
    let mut home = with_cache().await;
    let id = "a".repeat(22);
    let song = format!("/getaa?s=1&u=x-sonos-spotify%3aspotify%253atrack%253a{id}%3fsn%3d3");
    let radio = "/getaa?s=1&u=x-rincon-mp3radio%3a%2f%2fexample";
    for (url, count) in [(&*song, 1), (radio, 4)] {
        home.world.lock().unwrap().covers = 0;
        for _ in 0..2 {
            home.until(|state| state.outputs().contains_key(&output(OFFICE)))
                .await;
            for _ in 0..2 {
                assert_eq!(home.engine.art(url).await.unwrap(), COVER);
            }
            restart(&mut home).await;
        }
        assert_eq!(home.world.lock().unwrap().covers, count, "{url}");
    }
}

#[tokio::test]
async fn searches_are_kept_until_their_person_is_gone() {
    let mut home = Home::set_up().await;
    let (sam, kids) = (profile("sam"), profile("kids"));
    let kept = |home: &Home, who| {
        let state = home.engine.state();
        let kept = state.searches().matching(who, "");
        kept.into_iter().map(str::to_owned).collect::<Vec<_>>()
    };
    for text in ["rain", "tram", "rain"] {
        home.engine.keep_search(&sam, text).unwrap();
    }
    home.engine.keep_search(&kids, "fox").unwrap();
    restart(&mut home).await;
    assert_eq!(kept(&home, &sam), ["rain", "tram"]);
    home.engine.forget_search(&sam, "tram").unwrap();
    home.engine.remove_person(&kids).unwrap();
    let error = home.engine.keep_search(&kids, "fox");
    assert!(matches!(error, Err(EngineError::UnknownProfile(_))));
    restart(&mut home).await;
    assert_eq!(kept(&home, &sam), ["rain"]);
    assert!(kept(&home, &kids).is_empty());
}

#[tokio::test]
async fn damaged_searches_do_not_keep_the_engine_from_starting() {
    let mut home = Home::set_up().await;
    let path = home.directory.path().join("searches.json");
    std::fs::write(&path, "nonsense").unwrap();
    restart(&mut home).await;
    let sam = profile("sam");
    assert!(home.engine.state().searches().matching(&sam, "").is_empty());
    home.engine.keep_search(&sam, "rain").unwrap();
    assert_eq!(
        home.config.store.searches().unwrap().matching(&sam, ""),
        ["rain"]
    );
}

#[tokio::test]
async fn nobody_gets_the_searches_of_somebody_before_them() {
    let home = Home::set_up().await;
    let kids = profile("kids");
    let kept = || {
        let state = home.engine.state();
        state.searches().matching(&kids, "").len()
    };
    home.engine.keep_search(&kids, "fox").unwrap();
    let in_the_way = home.directory.path().join("searches.new");
    std::fs::create_dir(&in_the_way).unwrap();
    let error = home.engine.keep_search(&kids, "rain");
    assert!(matches!(error, Err(EngineError::Store(_))));
    assert_eq!(kept(), 1, "what is not saved is not shown");
    home.engine.remove_person(&kids).unwrap_err();
    std::fs::remove_dir(&in_the_way).unwrap();
    assert_eq!(home.engine.add_person("Kids").unwrap(), kids);
    assert_eq!(kept(), 0);
}
